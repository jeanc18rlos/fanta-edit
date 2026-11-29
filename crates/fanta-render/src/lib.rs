//! The Skia raster backend for the Fanta engine.
//!
//! [`RasterRenderer`] takes a [`fanta_doc::Scene`] + [`fanta_doc::Viewport`]
//! and paints it two ways from one code path:
//!
//! 1. Into its **own CPU-backed Skia surface** — read back with
//!    [`RasterRenderer::copy_rgba`] / [`RasterRenderer::encode_png`]. This is
//!    the headless / export / golden-test path.
//! 2. Onto an **externally owned Skia canvas** via
//!    [`RasterRenderer::render_to_canvas`] — the seam a host's live-window
//!    present uses with a GPU-backed (e.g. Ganesh/Metal) surface. Both paths
//!    share the same scene walk; backend rasterization can differ at antialiased edges.
//!
//! The scene model stays renderer-agnostic (`fanta-doc` has no Skia
//! dependency — ARCHITECTURE.md §2); this crate is where Skia is allowed.
//! Effects (drop/inner shadows, layer/background blurs), blend modes, masks,
//! component-instance expansion, variable resolution, culling, and the
//! image/instance caches live here (ARCHITECTURE.md §4–§5).
//!
//! The optional `gpu` feature also supports retained translation sessions on
//! backend-compatible private surfaces. The host owns GPU submission and presentation.

#![allow(clippy::result_large_err)]
#![cfg_attr(not(test), forbid(unsafe_code))]
#![cfg_attr(test, deny(unsafe_code))]

pub mod asset;
mod bounds;
pub mod color;
pub mod image;
pub mod paint;
pub mod path;
pub mod raster;
pub mod sampling;
pub mod transform;

pub use asset::{
    AssetResolver, DecodeListener, DecodedImage, InMemoryAssetResolver, LazyAssetResolver,
    LevelLookup, LeveledImage, decode_image_bytes, encoded_image_dimensions,
};
pub use bounds::visual_world_bounds;
pub use color::{to_sk_color, to_sk_color4f};
pub use fanta_text::{FontGenerationObserver, LayoutEngine, ProjectFonts, register_project_fonts};
pub use image::{
    FitRects, ImageCache, ImageDecode, ImageDraw, ImageSource, crop_to_pixels, draw_decoded_image,
    draw_image_cached, fit_src_dst,
};
pub use paint::{fill_to_paint, stroke_to_paint};
pub use path::to_sk_path;
// `vector_outline_sk_path`: track svg-prod — the effective vector outline,
// shared with the app's flatten/outline/simplify geometry ops.
pub use raster::{
    CameraCacheMetrics, CameraCacheResult, MediaPlayback, RasterRenderer, RenderError,
    RenderInputs, RenderMetrics, RetainedBuildMetrics, RetainedError, RetainedFrame,
    RetainedFrameMetrics, RetainedTranslationSession, SplitError, SplitPhase, SplitSpec,
    SvgRenderOptions, SvgRenderOutput, TextPathAffinity, TextPathCaretSegment, TextPathPosition,
    TextPathSelectionQuad, TextPathVisualDirection, TextRenderContext, measure_text_node,
    missing_font_families, rounded_rect_contains_point, solve_doc_layout, solve_scene_layout,
    text_caret_rect, text_first_baseline, text_hit_test, text_line_height, text_node_outline,
    text_path_caret_segment, text_path_caret_segment_at, text_path_contains_point,
    text_path_hit_test, text_path_hit_test_position, text_path_selection_quads,
    text_path_visual_bounds, text_path_visual_line_edge, text_path_visual_neighbor,
    text_path_visual_selection_edge, text_selection_rects, vector_contains_point,
    vector_outline_sk_path,
};
#[cfg(feature = "metal")]
pub use raster::{GraphiteSubmissionMetrics, RetainedGpuTarget, RetainedGraphiteContext};
pub use transform::to_sk_matrix;
