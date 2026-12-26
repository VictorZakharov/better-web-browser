use super::*;

fn layout_image_metadata(images: &HashMap<String, DecodedImage>) -> HashMap<String, DecodedImage> {
    images
        .iter()
        .map(|(key, image)| {
            (
                key.clone(),
                DecodedImage {
                    width: image.width,
                    height: image.height,
                    // CSS layout needs intrinsic dimensions and the stable resource key, not a
                    // second copy of immutable BGRA pixels. Painting always uses the owning Page.
                    bgra: Arc::from([]),
                },
            )
        })
        .collect()
}

impl Page {
    /// Creates the narrow page snapshot used by synchronous CSSOM View layout flushes.
    ///
    /// The DOM clone retains the same node graph and mutation identity. Resource and stylesheet
    /// state is copied at rendering checkpoints, while styles are refreshed separately so script
    /// geometry observes mutations made in the current task. The snapshot shares the page's
    /// retained box tree and post-layout index, which validate themselves against the DOM and
    /// either page's styles, and replays the page's retained layouts wherever they still hold.
    pub(crate) fn layout_snapshot(&self) -> Self {
        Self {
            dom: self.dom.clone(),
            title: self.title.clone(),
            source_url: self.source_url.clone(),
            character_set: self.character_set.clone(),
            base_url: self.base_url.clone(),
            resources: Vec::new(),
            media_selections: HashMap::new(),
            next_media_selection_id: 1,
            scripts: Vec::new(),
            external_stylesheets: self.external_stylesheets.clone(),
            stylesheet_sources: self.stylesheet_sources.clone(),
            stylesheet_discovery: None,
            font_faces_cache: std::cell::RefCell::new(None),
            cached_styles: None,
            previous_styles: None,
            styled_version: None,
            style_seed: self.style_seed_for_snapshot(),
            deferred_style_invalidation: None,
            changed_nodes: Default::default(),
            images: layout_image_metadata(&self.images),
            canvas_gpu_frames: HashMap::new(),
            image_origin_clean: HashMap::new(),
            image_updates: HashSet::new(),
            filter_sources: Default::default(),
            scripting_enabled: self.scripting_enabled,
            hidden_media_video: self.hidden_media_video.clone(),
            inline_svgs: self.inline_svgs.snapshot(),
            fonts: Vec::new(),
            diagnostics: Vec::new(),
            media_environment: self.media_environment,
            layout_viewport: self.layout_viewport,
            resource_profile: Default::default(),
            document_base: Default::default(),
            resource_elements: Default::default(),
            style_images_pending: false,
            layout_reuse: std::rc::Rc::new(std::cell::RefCell::new(
                crate::engine::layout::engine::reuse::LayoutReuse::replaying(&self.layout_reuse),
            )),
            layout_box_tree: std::rc::Rc::clone(&self.layout_box_tree),
            wanted_contents: std::rc::Rc::clone(&self.wanted_contents),
            layout_stats: Default::default(),
            layout_index: std::rc::Rc::clone(&self.layout_index),
            layout_image_reads: Default::default(),
        }
    }

    /// Copies source and resource state. The snapshot keeps its independent styles only while
    /// the page has none describing the current document to seed it with.
    pub(crate) fn synchronize_layout_snapshot(&mut self, source: &Self) {
        let style_sources_changed = self.source_url != source.source_url
            || self.stylesheet_sources != source.stylesheet_sources
            || self.media_environment != source.media_environment;
        self.dom = source.dom.clone();
        self.title = source.title.clone();
        self.source_url = source.source_url.clone();
        self.character_set = source.character_set.clone();
        self.base_url = source.base_url.clone();
        self.external_stylesheets = source.external_stylesheets.clone();
        self.stylesheet_sources = source.stylesheet_sources.clone();
        self.stylesheet_discovery = None;
        self.font_faces_cache.borrow_mut().take();
        self.images = layout_image_metadata(&source.images);
        self.inline_svgs.synchronize(&source.inline_svgs);
        self.scripting_enabled = source.scripting_enabled;
        self.hidden_media_video
            .clone_from(&source.hidden_media_video);
        self.media_environment = source.media_environment;
        self.layout_viewport = source.layout_viewport;
        self.layout_reuse
            .borrow_mut()
            .replay_from(&source.layout_reuse);
        self.layout_box_tree = std::rc::Rc::clone(&source.layout_box_tree);
        self.layout_index = std::rc::Rc::clone(&source.layout_index);
        self.style_seed = source.style_seed_for_snapshot();
        // Styles this snapshot refreshed itself drift from the page's: both restyle the same
        // changes with distinct layout generations, so the page's retained layouts of every
        // subtree changed since the fork stop matching. A current page reseeds them instead.
        if style_sources_changed || self.style_seed.is_some() {
            self.cached_styles = None;
            self.previous_styles = None;
        }
    }

    /// The page's styles, when they describe the document exactly as it is now.
    ///
    /// The seed holds a weak reference. The page replaces or unwraps its styles before changing
    /// them, so a seed that still upgrades holds exactly the styles of this synchronization.
    fn style_seed_for_snapshot(&self) -> Option<StyleSeed> {
        let (width, height, styles) = self.cached_styles.as_ref()?;
        (self.deferred_style_invalidation.is_none()
            && self.styled_version == Some(self.dom.document.subtree_mutation_version()))
        .then(|| StyleSeed {
            styles: std::rc::Rc::downgrade(styles),
            width: *width,
            height: *height,
        })
    }

    /// Starts a snapshot without styles from its seed instead of computing the whole document.
    ///
    /// Only the first flush after the snapshot's styles were dropped adopts a seed, and every
    /// such drop happens at a synchronization, so no earlier flush has consumed script
    /// mutations made after the seed's document version. The flush's invalidation therefore
    /// covers every change since then, and the seeded set refreshes like the page's own.
    pub(super) fn adopt_style_seed(&mut self) -> bool {
        let seed = self.style_seed.take();
        if self.cached_styles.is_some() || self.previous_styles.is_some() {
            return false;
        }
        let Some(seed) = seed else {
            return false;
        };
        let Some(styles) = seed.styles.upgrade() else {
            return false;
        };
        // A different flush viewport takes the cached path's media-environment refresh.
        self.cached_styles = Some((seed.width, seed.height, std::rc::Rc::new(styles.fork())));
        true
    }

    /// Seeds a snapshot whose seed the page has replaced since the last synchronization, which a
    /// checkpoint that restyles the page and keeps its layout does. Returns whether it did.
    pub(crate) fn renew_style_seed(&mut self, source: &Self) -> bool {
        let lost = self.cached_styles.is_none()
            && self.previous_styles.is_none()
            && self
                .style_seed
                .as_ref()
                .is_some_and(|seed| seed.styles.strong_count() == 0);
        if !lost
            || self.stylesheet_sources != source.stylesheet_sources
            || self.media_environment != source.media_environment
        {
            return false;
        }
        self.style_seed = source.style_seed_for_snapshot();
        self.style_seed.is_some()
    }

    /// Whether the next flush will start from a seed of the current document. Every mutation
    /// script recorded so far is then in the seed, so the flush needs only later ones.
    pub(crate) fn awaits_style_seed(&self) -> bool {
        self.cached_styles.is_none() && self.previous_styles.is_none() && self.style_seed.is_some()
    }
}

/// A weak reference to a page's styles, current at a snapshot synchronization.
#[derive(Debug)]
pub(super) struct StyleSeed {
    styles: std::rc::Weak<StyleSet>,
    width: f32,
    height: f32,
}

#[cfg(test)]
mod seed_tests;

#[cfg(test)]
mod tests {
    use super::*;

    struct FixedMeasurer;
    impl crate::engine::TextMeasurer for FixedMeasurer {
        fn measure(&mut self, text: &str, font: &crate::engine::FontSpec) -> (f32, f32) {
            (text.chars().count() as f32 * font.size * 0.5, font.size)
        }
    }

    #[test]
    fn sparse_layout_snapshots_preserve_visible_geometry_and_hidden_subtrees() {
        for markup in [
            "<body><div style='display:none'><section><span>hidden</span></section></div><p>visible</p>",
            "<html style='display:none'><body><p>hidden document</p>",
            "<body style='display:none'><main><p>hidden body</p></main>",
            "<body><button>Play<span style='display:none'><svg width=100 height=100></svg><i>hidden label</i></span></button>",
            "<body><div style='display:contents'><p>visible contents</p></div>",
        ] {
            let page = Page::parse(markup, "https://example.com/");
            let mut snapshot = page.layout_snapshot();
            snapshot.refresh_layout_styles_after_invalidation_for_viewport(
                800.0,
                600.0,
                &crate::engine::invalidation::RenderInvalidation::full(page.dom.document.id()),
            );
            let full = crate::engine::layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
            let sparse = crate::engine::layout_page(&snapshot, 800.0, 600.0, &mut FixedMeasurer);
            assert_eq!(sparse.node_bounds, full.node_bounds, "{markup}");
            assert_eq!(sparse.content_height, full.content_height, "{markup}");
        }
    }

    #[test]
    fn deferred_snapshot_styles_observe_new_sources_and_current_dom() {
        let mut page = Page::parse("<p>geometry</p>", "https://example.com/");
        let mut snapshot = page.layout_snapshot();
        let invalidation =
            crate::engine::invalidation::RenderInvalidation::full(page.dom.document.id());
        for width in [120, 240] {
            page.stylesheet_sources = vec![crate::engine::css::StylesheetSource::injected(
                "https://example.com/style.css",
                format!("p {{ width: {width}px; height: 30px }}"),
            )];
            let paragraph = page.dom.elements_named("p").next().unwrap();
            paragraph.set_attr("style", "padding: 2px");
            snapshot.synchronize_layout_snapshot(&page);
            assert!(snapshot.cached_styles.is_none());
            // The synchronous geometry read, not snapshot publication, initializes styles.
            let refresh = snapshot.refresh_layout_styles_after_invalidation_for_viewport(
                800.0,
                600.0,
                &invalidation,
            );
            assert!(refresh.full_rebuild);
            let expected = crate::engine::layout_page(&page, 800.0, 600.0, &mut FixedMeasurer);
            let actual = crate::engine::layout_page(&snapshot, 800.0, 600.0, &mut FixedMeasurer);
            assert_eq!(actual.node_bounds, expected.node_bounds);
            assert_eq!(actual.content_height, expected.content_height);
        }
    }

    #[test]
    fn layout_snapshots_retain_image_dimensions_without_copying_pixels() {
        let mut page = Page::parse("<img src='hero.png'>", "https://example.com/");
        page.images.insert(
            "https://example.com/hero.png".into(),
            DecodedImage {
                width: 3,
                height: 2,
                bgra: vec![7; 24].into(),
            },
        );

        let mut snapshot = page.layout_snapshot();
        let image = &snapshot.images["https://example.com/hero.png"];
        assert_eq!((image.width, image.height), (3, 2));
        assert!(image.bgra.is_empty());
        assert_eq!(page.images["https://example.com/hero.png"].bgra.len(), 24);

        page.images.insert(
            "https://example.com/hero.png".into(),
            DecodedImage {
                width: 5,
                height: 4,
                bgra: vec![9; 80].into(),
            },
        );
        snapshot.synchronize_layout_snapshot(&page);
        let image = &snapshot.images["https://example.com/hero.png"];
        assert_eq!((image.width, image.height), (5, 4));
        assert!(image.bgra.is_empty());
    }
}
