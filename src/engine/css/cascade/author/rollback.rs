//! What `revert-layer` goes back to while the author cascade is applied.
use super::*;

pub(super) struct Rollback {
    /// The style below the author origin. None when nothing can revert a layer: text nodes and
    /// most elements need no baselines, and each clone copies the whole computed style.
    origin: Option<ComputedStyle>,
    normal_history: Vec<(LayerKey, ComputedStyle)>,
    /// None until a normal author layer ends: the origin is the end of the normal cascade.
    normal_end: Option<ComputedStyle>,
    current: Option<LayerKey>,
}

impl Rollback {
    pub(super) fn new(style: &ComputedStyle, needed: bool) -> Self {
        Self {
            origin: needed.then(|| style.clone()),
            normal_history: Vec::new(),
            normal_end: None,
            current: None,
        }
    }

    /// The baseline of `layer`, when its first declaration is next and baselines are needed.
    pub(super) fn enter(
        &mut self,
        layer: LayerKey,
        style: &ComputedStyle,
    ) -> Option<ComputedStyle> {
        if self.current == Some(layer) {
            return None;
        }
        let ended = self.current.replace(layer);
        let origin = self.origin.as_ref()?;
        if let Some(ended) = ended.filter(|ended| ended.band == LayerKey::NORMAL_RULES) {
            self.normal_history.push((ended, style.clone()));
            self.normal_end = Some(style.clone());
        }
        Some(match layer.band {
            LayerKey::IMPORTANT_RULES => normal_prefix(&self.normal_history, origin, layer),
            LayerKey::IMPORTANT_INLINE => self.normal_end.as_ref().unwrap_or(origin).clone(),
            _ => style.clone(),
        })
    }
}
