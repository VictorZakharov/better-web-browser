use super::*;
use crate::engine::dom;
mod audio_codecs;
mod audio_data;
mod blob_images;
mod dom_parser;
mod opus_capabilities;
mod serialization;
mod svg_viewbox;
mod url_pattern;
mod url_resolution;
mod video_codecs;
mod wake_lock;
mod worker_packet_delivery;
mod xhr_document;
mod zoom_geometry;

pub(super) fn execute_html(html: &str) -> (super::super::dom::Dom, ScriptOutcome) {
    let dom = dom::parse_with_scripting(html, true);
    let scripts = dom
        .elements_named("script")
        .map(|node| ScriptInput {
            source_url: "https://example.com/#inline".into(),
            code: node.text_content(),
            node,
            kind: ScriptKind::Classic,
            fetch_options: ScriptFetchOptions::for_kind(ScriptKind::Classic),
            finish_lifecycle: true,
        })
        .collect::<Vec<_>>();
    let outcome = execute(dom.document.clone(), "https://example.com/", &scripts);
    (dom, outcome)
}

mod adjacent_insertion;
mod attributes;
mod beacon;
mod bindings;
mod bitmap_codecs;
mod bitmap_options;
mod bitmap_pixels;
mod bitmap_renderer;
mod bitmap_resize;
mod cache_storage;
mod canvas;
mod canvas_affine_stroke;
mod canvas_bitmap;
mod canvas_blend;
mod canvas_clipped_shaders;
mod canvas_clipped_solid;
mod canvas_composite_layers;
mod canvas_context_settings;
mod canvas_curve_geometry;
mod canvas_dashed_stroke;
mod canvas_dimensions;
mod canvas_drawing_state_bindings;
mod canvas_fill_coverage;
mod canvas_filter;
mod canvas_filter_color;
mod canvas_filter_surface;
mod canvas_focus_ring;
mod canvas_font_loading;
mod canvas_gradient_mask;
mod canvas_gradients;
mod canvas_image_data;
mod canvas_image_data_bindings;
mod canvas_image_draw_bindings;
mod canvas_image_paint;
mod canvas_image_rectangles;
mod canvas_image_usability;
mod canvas_large_paths;
mod canvas_later;
mod canvas_line_state;
mod canvas_mask_reuse;
mod canvas_native_stroke;
mod canvas_offscreen_bindings;
mod canvas_origin_clean;
mod canvas_origin_clean_intrinsics;
mod canvas_packed_geometry;
mod canvas_path_batch;
mod canvas_path_bindings;
mod canvas_patterns;
mod canvas_presentation;
mod canvas_presentation_privacy;
mod canvas_private_state;
mod canvas_private_wire;
mod canvas_rect_coverage;
mod canvas_rectangle_bindings;
mod canvas_region;
mod canvas_shadow;
mod canvas_shadow_path;
mod canvas_solid_mask;
mod canvas_solid_path;
mod canvas_stroke_coverage;
mod canvas_stroke_styles;
mod canvas_svg_path;
#[cfg(windows)]
mod canvas_text;
mod canvas_text_metrics;
mod canvas_text_paint;
#[cfg(windows)]
mod canvas_text_scale;
mod canvas_text_shadow;
#[cfg(windows)]
mod canvas_text_shaping;
#[cfg(windows)]
mod canvas_text_spacing;
mod canvas_transfers;
mod canvas_transform;
#[cfg(windows)]
mod canvas_web_fonts;
mod channel_messaging;
mod check_visibility;
mod checkable;
mod child_collections;
mod collections;
mod compatibility;
mod conditional_query_integration;
mod connected_images;
mod crypto;
mod csp_events;
mod css_animations;
mod css_math_components;
mod css_math_grid;
mod css_math_scalars;
mod css_math_spacing;
mod css_math_times;
mod css_token_boundaries;
mod css_transitions;
mod cssom;
mod cssom_layers;
mod cssom_nesting;
mod cssom_owned;
mod cssom_view;
mod cssom_view_scroll;
mod custom_element_provenance;
mod custom_element_scopes;
mod custom_elements;
mod declarative_shadow;
mod declarative_shadow_slots;
mod detached_nodes;
mod document_construction;
mod document_streams;
mod drag_drop;
mod dynamic_style;
mod editing_hosts;
mod element_scrolling;
mod embedded_elements;
mod encoding_capabilities;
mod event_handler_attributes;
mod event_source;
mod events;
mod feature_presence;
mod file_api;
mod file_input;
mod focus_selectors;
mod font_css_environment;
mod font_css_ownership;
mod font_face_events;
mod font_features;
mod font_loading;
mod font_loading_tasks;
mod font_request_policy;
mod font_sources;
mod font_variants;
mod form_data_lifecycle;
mod form_length_reflection;
mod form_review_regressions;
mod form_selectors;
mod form_state;
mod form_submission;
mod form_submit_reset;
mod form_temporal_values;
mod form_user_edits;
mod form_validity;
mod forms;
mod fragment_geometry;
mod fragment_navigation;
mod fragment_parsing;
mod fullscreen;
#[cfg(windows)]
mod gamepads;
mod get_html;
mod history;
mod hyperlinks;
mod image_decoders;
mod image_input;
mod inserted_scripts;
mod intersection_observer;
mod media;
mod media_audio_tracks;
mod media_capabilities;
mod media_container_capabilities;
mod media_diagnostics;
mod media_queries;
mod media_queries_idl;
mod media_readiness;
mod media_source_initial;
mod media_source_live;
mod media_source_muxed;
mod media_source_replacement;
mod media_source_segments;
mod media_source_tracks;
mod media_track_indexed;
mod media_video_tracks;
mod metadata;
mod meter_progress_numeric;
mod microtasks;
mod modules;
mod mutations;
mod native_editing;
mod native_text_selection;
mod navigator;
mod network;
mod network_body;
mod network_diagnostics;
mod network_images;
mod network_integrity;
mod node_constructors;
mod node_equality;
mod node_standard;
mod nodes;
mod parse_html_unsafe;
mod performance;
mod point_queries;
mod pointer_hover;
mod pointer_lock;
mod popover;
mod private_bridge;
mod published_geometry;
mod ranges;
mod repeated_walks;
mod request_state;
mod resize_observer;
mod scoped_invalidation;
mod selectors;
mod shadow_cloning;
mod shadow_dom;
mod shadow_focus;
mod shadow_part_idl;
mod storage_event;
mod storage_manager;
mod streams_bytes;
mod streams_compression;
mod streams_encoding;
mod streams_pipe;
mod streams_transform;
mod structured_clone_buffers;
mod style_declaration;
mod svg;
mod table_elements;
mod table_geometry;
mod tasks;
mod template_inertness;
mod template_shadow_reflection;
mod text_control_selection;
mod text_control_selection_snapshots;
mod text_direction;
mod text_encoding;
mod text_tracks;
mod timer_diagnostics;
mod traversal;
mod trusted_types;
mod video_frames;
mod web_animations;
mod web_animations_easing;
mod web_animations_interfaces;
mod web_animations_keyframes;
mod web_animations_options;
mod web_animations_playback;
mod web_animations_replacement;
mod web_audio;
mod web_audio_analyser;
mod web_audio_automation;
mod web_audio_biquad;
mod web_audio_buffer_acquisition;
mod web_audio_buffer_copies;
mod web_audio_buffer_idl;
mod web_audio_capture;
mod web_audio_channel_constraints;
mod web_audio_channel_modes;
mod web_audio_channel_options;
mod web_audio_channels;
mod web_audio_compressor;
mod web_audio_connections;
mod web_audio_convolver;
mod web_audio_decode;
mod web_audio_delay;
mod web_audio_delay_layouts;
mod web_audio_enum_conversion;
mod web_audio_feedback;
mod web_audio_feedback_edits;
mod web_audio_filter_layouts;
mod web_audio_iir;
mod web_audio_interfaces;
mod web_audio_live;
mod web_audio_live_timing;
mod web_audio_modulation;
mod web_audio_periodic_wave;
mod web_audio_processor_channels;
mod web_audio_resources;
mod web_audio_routing_fixture;
mod web_audio_routing_resources;
mod web_audio_script_blocks;
mod web_audio_script_lifecycle;
mod web_audio_script_live;
mod web_audio_script_pcm;
mod web_audio_script_processor;
mod web_audio_spatial;
mod web_audio_spatial_options;
mod web_audio_speaker_matrix;
mod web_audio_suspend;
mod web_audio_voice_lifetime;
mod web_audio_waveshaper;
mod web_audio_waveshaper_oversample;
#[cfg(windows)]
mod webgl;
#[cfg(windows)]
mod webgl_argument_brands;
mod webgl_attributes;
pub(super) mod webgl_compressed_textures;
#[cfg(windows)]
mod webgl_contracts;
mod webgl_depth_textures;
pub(super) mod webgl_draw_buffers;
#[cfg(windows)]
mod webgl_float_blend;
mod webgl_float_copy;
mod webgl_float_sampling;
mod webgl_float_textures;
#[cfg(windows)]
mod webgl_fragment_depth;
mod webgl_framebuffer_lifetimes;
mod webgl_indexed_blend;
#[cfg(windows)]
mod webgl_instancing;
mod webgl_khronos_reporter;
#[cfg(windows)]
mod webgl_lifecycle;
mod webgl_multi_draw;
mod webgl_multi_draw_capture;
#[cfg(windows)]
mod webgl_numeric_arguments;
#[cfg(windows)]
mod webgl_numeric_lists;
#[cfg(windows)]
mod webgl_numeric_unions;
#[cfg(windows)]
mod webgl_offscreen_presentation;
mod webgl_parallel_compile;
#[cfg(windows)]
mod webgl_presentation;
mod webgl_private_wire;
#[cfg(windows)]
mod webgl_shader_extensions;
#[cfg(windows)]
mod webgl_shader_validation;
mod webgl_srgb;
mod webgl_stencil_masks;
#[cfg(windows)]
mod webgl_texture_lod;
mod webgl_texture_restoration;
mod webgl_uniform_reflection;
#[cfg(windows)]
mod webgl_vertex_arrays;
#[cfg(windows)]
mod webgpu;
mod websocket;
mod window_named_access;
mod workers;
mod xhr_reuse;
mod xpath;
