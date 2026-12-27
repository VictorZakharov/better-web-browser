//! A renderer session that does not depend on how fast the parser is.
//!
//! The parser lets the page paint after a few milliseconds, so on a busy machine a document
//! presents itself before its first script has run. The browser acknowledges such a frame and
//! lets the parser go on. This session does the same, and hands out one event for the whole
//! stretch, as if the parser had never paused. A parser that waits for the network is not
//! affected: what it presents meanwhile reaches the test.

use better_web_browser::limits::{
    RENDERER_UNRESPONSIVE_KILL_TIMEOUT, RENDERER_UNRESPONSIVE_TIMEOUT,
};
use better_web_browser::renderer_process::{
    RendererEvent, RendererLaunchOptions, RendererSession as Session,
};
use better_web_browser::renderer_protocol::{
    AccessibilityUpdate, DocumentId, DocumentStart, DocumentState,
    RENDERER_DIAGNOSTIC_PARSER_YIELDED, RendererPresentation, RendererRuntimeUpdate,
    ResourceDestination, RuntimeReport,
};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ops::{Deref, DerefMut};
use std::time::{Duration, Instant};

/// How long the browser lets a page be silent before it ends the page.
const BROWSER_PATIENCE: Duration =
    RENDERER_UNRESPONSIVE_TIMEOUT.saturating_add(RENDERER_UNRESPONSIVE_KILL_TIMEOUT);

pub(crate) struct RendererSession {
    session: Session,
    /// Every wait lasts at least this long.
    shortest_wait: Duration,
    /// The parser had more to do when it finished its last task.
    yielded: Cell<bool>,
    held: RefCell<Option<RendererEvent>>,
    /// The first task of a complete document is not over. What it asks for waits, so that a test
    /// cannot answer before the scripts of the document have run.
    loading: Cell<bool>,
    waiting: RefCell<VecDeque<RendererEvent>>,
    /// How many of the waiting events came before the first frame, and are handed out before it.
    before_frame: Cell<usize>,
}

impl Deref for RendererSession {
    type Target = Session;

    fn deref(&self) -> &Session {
        &self.session
    }
}

impl DerefMut for RendererSession {
    fn deref_mut(&mut self) -> &mut Session {
        &mut self.session
    }
}

impl RendererSession {
    pub(crate) fn launch(options: RendererLaunchOptions) -> Result<Self, String> {
        Ok(Self {
            session: Session::launch(options)?,
            shortest_wait: Duration::ZERO,
            yielded: Cell::new(false),
            held: RefCell::new(None),
            loading: Cell::new(false),
            waiting: RefCell::default(),
            before_frame: Cell::new(0),
        })
    }

    /// Launches a renderer for a page that draws with the graphics device.
    ///
    /// While the driver frees what other processes used, a call into it can take seconds on a
    /// busy machine. Such a page gets the browser's own time limit instead of the tests' short one.
    pub(crate) fn launch_graphics(mut options: RendererLaunchOptions) -> Result<Self, String> {
        options.unresponsive_timeout = BROWSER_PATIENCE;
        let mut session = Self::launch(options)?;
        session.shortest_wait = BROWSER_PATIENCE + Duration::from_secs(1);
        Ok(session)
    }

    pub(crate) fn ping(&self, timeout: Duration) -> Result<(), String> {
        self.session.ping(timeout.max(self.shortest_wait))
    }

    pub(crate) fn terminate_in_background(self) {
        self.session.terminate_in_background();
    }

    pub(crate) fn load_document(
        &self,
        start: DocumentStart,
        state: DocumentState,
        body: Vec<u8>,
    ) -> Result<(), String> {
        self.loading.set(true);
        self.session.load_document(start, state, body)
    }

    pub(crate) fn wait_for_event(&self, timeout: Duration) -> Result<RendererEvent, String> {
        if !self.loading.get()
            && let Some(event) = self.waiting.borrow_mut().pop_front()
        {
            return Ok(event);
        }
        let event = self.next_event(timeout);
        self.loading.set(false);
        let before_frame = self.before_frame.take();
        let mut waiting = self.waiting.borrow_mut();
        match event {
            // An error is only news when nothing arrived before it.
            Err(error) => waiting.pop_front().ok_or(error),
            Ok(event) if before_frame == 0 => Ok(event),
            Ok(event) => {
                waiting.insert(before_frame, event);
                Ok(waiting.pop_front().expect("a waiting event"))
            }
        }
    }

    fn next_event(&self, timeout: Duration) -> Result<RendererEvent, String> {
        let deadline = Instant::now() + timeout.max(self.shortest_wait);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            let event = self.session.wait_for_event(remaining)?;
            if is_yield(&event) {
                self.yielded.set(true);
                continue;
            }
            let Some(document) = document_of(&event) else {
                let request = matches!(event, RendererEvent::FetchBatch { .. });
                if self.loading.get() && (request || !self.waiting.borrow().is_empty()) {
                    let after_frame = self.held.borrow().is_some() && starts_worker(&event);
                    self.waiting.borrow_mut().push_back(event);
                    if !after_frame {
                        self.before_frame.set(self.before_frame.get() + 1);
                    }
                    continue;
                }
                return Ok(event);
            };
            let event = match self.held.take() {
                Some(held) if document_of(&held) == Some(document) => join(held, event),
                _ => event,
            };
            if !self.yielded.take() {
                return Ok(event);
            }
            if let RendererEvent::Presentation(presentation) = &event {
                super::acknowledge(self, presentation);
            }
            self.held.replace(Some(event));
            self.session.advance_time(document, Duration::ZERO, 0)?;
        }
    }
}

/// The page starts its workers once its own first task, frame included, is over.
fn starts_worker(event: &RendererEvent) -> bool {
    matches!(event, RendererEvent::FetchBatch { requests, .. }
        if requests.iter().all(|request| request.head.destination == ResourceDestination::Worker))
}

fn is_yield(event: &RendererEvent) -> bool {
    matches!(event, RendererEvent::Diagnostic { code, .. } if *code == RENDERER_DIAGNOSTIC_PARSER_YIELDED)
}

/// Only the two events that end a task of the document have one.
fn document_of(event: &RendererEvent) -> Option<DocumentId> {
    match event {
        RendererEvent::Presentation(presentation) => Some(presentation.document),
        RendererEvent::RuntimeUpdate(update) => Some(update.document),
        _ => None,
    }
}

fn join(earlier: RendererEvent, later: RendererEvent) -> RendererEvent {
    match (earlier, later) {
        (RendererEvent::Presentation(earlier), RendererEvent::Presentation(later)) => {
            RendererEvent::Presentation(Box::new(join_presentations(*earlier, *later)))
        }
        (RendererEvent::Presentation(mut earlier), RendererEvent::RuntimeUpdate(later)) => {
            earlier.runtime = join_runtimes(earlier.runtime, later.runtime);
            earlier.next_timer_micros = later.next_timer_micros;
            RendererEvent::Presentation(earlier)
        }
        (RendererEvent::RuntimeUpdate(earlier), RendererEvent::Presentation(mut later)) => {
            later.runtime = join_runtimes(earlier.runtime, later.runtime);
            later.clock_advanced = earlier.clock_advanced;
            RendererEvent::Presentation(later)
        }
        (RendererEvent::RuntimeUpdate(earlier), RendererEvent::RuntimeUpdate(later)) => {
            RendererEvent::RuntimeUpdate(Box::new(RendererRuntimeUpdate {
                clock_advanced: earlier.clock_advanced,
                runtime: join_runtimes(earlier.runtime, later.runtime),
                ..*later
            }))
        }
        (_, later) => later,
    }
}

/// The later picture of the page, with the resources that only the earlier one brought.
fn join_presentations(
    earlier: RendererPresentation,
    mut later: RendererPresentation,
) -> RendererPresentation {
    later.clock_advanced = earlier.clock_advanced;
    let missing = |image: &better_web_browser::renderer_protocol::PresentedImage| {
        !later.retired_image_keys.contains(&image.url)
            && !later.images.iter().any(|newer| newer.url == image.url)
    };
    let images: Vec<_> = earlier.images.into_iter().filter(missing).collect();
    later.images.splice(0..0, images);
    later
        .retired_image_keys
        .splice(0..0, earlier.retired_image_keys);
    if later.glyph_epoch == earlier.glyph_epoch {
        later.glyphs.splice(0..0, earlier.glyphs);
    }
    later.runtime = join_runtimes(earlier.runtime, later.runtime);
    later.accessibility = join_trees(earlier.accessibility, later.accessibility);
    later
}

fn join_trees(earlier: AccessibilityUpdate, mut later: AccessibilityUpdate) -> AccessibilityUpdate {
    if later.full {
        return later;
    }
    let kept = earlier.nodes.into_iter().filter(|node| {
        !later.removed.contains(&node.id) && !later.nodes.iter().any(|newer| newer.id == node.id)
    });
    let nodes: Vec<_> = kept.collect();
    later.nodes.splice(0..0, nodes);
    later.full = earlier.full;
    if later.full {
        later.added.clear();
        later.removed.clear();
    } else {
        later.added.splice(0..0, earlier.added);
        later.removed.splice(0..0, earlier.removed);
    }
    later
}

fn join_runtimes(earlier: RuntimeReport, mut later: RuntimeReport) -> RuntimeReport {
    later.scripts_executed += earlier.scripts_executed;
    later.dom_mutations += earlier.dom_mutations;
    later.errors.splice(0..0, earlier.errors);
    later.console.splice(0..0, earlier.console);
    later.diagnostics.splice(0..0, earlier.diagnostics);
    later.history_actions.splice(0..0, earlier.history_actions);
    later.cookie_updates.splice(0..0, earlier.cookie_updates);
    later
        .wheel_acknowledgements
        .splice(0..0, earlier.wheel_acknowledgements);
    later.viewport_wheel_delta_y += earlier.viewport_wheel_delta_y;
    later.viewport_scroll_y = later.viewport_scroll_y.or(earlier.viewport_scroll_y);
    later.history_traversal_ack = later
        .history_traversal_ack
        .or(earlier.history_traversal_ack);
    later.native_text_rejection = later
        .native_text_rejection
        .or(earlier.native_text_rejection);
    later.wheel_has_blocking_listeners = later
        .wheel_has_blocking_listeners
        .or(earlier.wheel_has_blocking_listeners);
    later.wheel_has_nested_scroll = later
        .wheel_has_nested_scroll
        .or(earlier.wheel_has_nested_scroll);
    if later.navigation_url.is_none() {
        later.navigation_url = earlier.navigation_url;
        later.navigation_options = earlier.navigation_options;
    }
    later.render_requested |= earlier.render_requested;
    later.runtime_stopped |= earlier.runtime_stopped;
    later.media = later.media.or(earlier.media);
    later
}
