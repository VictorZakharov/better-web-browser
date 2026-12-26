pub mod affine;
pub mod css;
pub mod display_list;
pub mod dom;
pub(crate) mod font;
pub(crate) mod fragment_navigation;
pub(crate) mod image_decode;
pub mod invalidation;
pub mod layout;
pub mod motion;
pub(crate) use breeze_platform::owner_cpu;
pub mod page;
pub(crate) mod pattern_eval;
pub mod rendering;
pub mod scheduler;
pub mod script;
mod stylesheet;
#[cfg(windows)]
pub(crate) use breeze_webgl as webgl;

pub use css::StyleRefreshStats;
pub(crate) use css::media::MediaEnvironment;
pub use display_list::{DisplayListDamage, same_display_item};
pub use font::WebFont;
pub use layout::{
    CheckableState, ControlKind, ControlSpec, DisplayItem, FontSpec, FormSpec, LayoutOutput,
    PositionedGlyph, RectF, SelectOption, ShapedText, TextMeasurer,
    layout_geometry_with_style_viewport, layout_page, layout_page_with_style_viewport,
};
pub use page::{DecodedImage, Page, PageResource};
pub(crate) use page::{decode_page_image, image_decodes_slowly};
pub use script::network::{ScriptDatabaseAction, ScriptWebSocketAction};
pub use script::{
    DynamicScriptRequest, ScriptClipboardAction, ScriptCredentialAction, ScriptDeviceAction,
    ScriptFetchAction, ScriptFetchEvent, ScriptFetchOptions, ScriptGeolocationAction, ScriptKind,
    ScriptMediaDeviceAction, ScriptNotificationAction, ScriptOutcome, ScriptProtocolHandlerAction,
    ScriptRuntime, ScriptSensorAction, ScriptSpeechAction, ScriptWorkerAction, UserInputEvent,
    UserInputModifiers, UserInputResult, WorkerPortEvent, WorkerRuntime, WorkerRuntimeOutcome,
    WorkerSourceLoader,
};
pub(crate) use stylesheet::AdoptedStyleSheet;
