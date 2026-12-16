export {};

declare global {
  type FnxHexColor = `#${string}`;

  interface FnxColor {
    readonly r: number;
    readonly g: number;
    readonly b: number;
    readonly a: number;
  }

  function fnxColor(value: FnxHexColor): FnxColor;

  function fnxElement(
    type: unknown,
    props: Readonly<Record<string, unknown>> | null,
    ...children: readonly unknown[]
  ): JSX.Element;

  type FnxPoint = readonly [number, number];
  type FnxSize = readonly [number, number];
  type FnxTransform = readonly [number, number, number, number, number, number];
  type FnxBlendMode =
    | "normal"
    | "multiply"
    | "screen"
    | "overlay"
    | "darken"
    | "lighten"
    | "color_dodge"
    | "color_burn"
    | "hard_light"
    | "soft_light"
    | "difference"
    | "exclusion"
    | "hue"
    | "saturation"
    | "color"
    | "luminosity"
    | "linear_burn"
    | "linear_dodge"
    | "darker_color"
    | "lighter_color"
    | "vivid_light"
    | "linear_light"
    | "pin_light"
    | "hard_mix"
    | "subtract"
    | "divide";

  interface FnxGradientStop {
    position: number;
    color: FnxColor;
  }

  type FnxGradient =
    | {
        kind: "linear";
        start: FnxPoint;
        end: FnxPoint;
        stops: readonly FnxGradientStop[];
      }
    | {
        kind: "radial";
        center: FnxPoint;
        radius: number;
        handles?: readonly [FnxPoint, FnxPoint];
        stops: readonly FnxGradientStop[];
      }
    | {
        kind: "angular";
        center: FnxPoint;
        start_angle: number;
        stops: readonly FnxGradientStop[];
      }
    | {
        kind: "diamond";
        center: FnxPoint;
        radius: number;
        handles?: readonly [FnxPoint, FnxPoint];
        stops: readonly FnxGradientStop[];
      };

  interface FnxImageAdjust {
    exposure?: number;
    contrast?: number;
    saturation?: number;
    temperature?: number;
    tint?: number;
    highlights?: number;
    shadows?: number;
  }

  type FnxImageFitMode = "fill" | "fit" | "stretch" | "tile";
  type FnxPatternTileType = "rectangular" | "horizontal_hexagonal" | "vertical_hexagonal";
  type FnxPatternHorizontalAlignment = "start" | "center" | "end";
  type FnxFill =
    | { kind: "solid"; color: FnxColor; blend?: FnxBlendMode }
    | { kind: "gradient"; gradient: FnxGradient; blend?: FnxBlendMode }
    | {
        kind: "image";
        /**
         * An asset id, or the path of the image file relative to the project
         * root (`"images/photo.png"`). A path stays as written; the file is
         * never copied into `assets/`.
         */
        asset: string;
        mode: FnxImageFitMode;
        opacity?: number;
        crop?: readonly [number, number, number, number];
        scale?: number;
        rotation?: number;
        blend?: FnxBlendMode;
        adjust?: FnxImageAdjust;
      }
    | {
        kind: "pattern";
        pattern: {
          source_node_id: string;
          tile_type?: FnxPatternTileType;
          scaling_factor?: number;
          spacing?: { x: number; y: number };
          horizontal_alignment?: FnxPatternHorizontalAlignment;
        };
        opacity?: number;
        blend?: FnxBlendMode;
      };

  interface FnxStroke {
    paint: FnxFill;
    width: number;
    cap?: "butt" | "round" | "square";
    join?: "miter" | "round" | "bevel";
    miter_limit?: number;
    dash?: readonly number[];
    align?: "center" | "inside" | "outside";
    per_side?: readonly [number, number, number, number];
  }

  interface FnxShadow {
    kind?: "drop" | "inner";
    color: FnxColor;
    blur: number;
    spread: number;
    offset: FnxPoint;
    show_behind_node?: boolean;
  }

  interface FnxBlur {
    kind?: "layer" | "background";
    radius: number;
  }

  interface FnxAutoLayout {
    /** `grid` places children in the frame's `grid` tracks. */
    mode: "horizontal" | "vertical" | "grid";
    spacing?: number;
    counter_spacing?: number;
    counter_auto_spacing?: boolean;
    padding?: readonly [number, number, number, number];
    include_strokes?: boolean;
    primary_align?: "start" | "center" | "end" | "space_between" | "space_evenly";
    counter_align?: "start" | "center" | "end" | "stretch" | "baseline";
    primary_sizing?: "fixed" | "hug";
    counter_sizing?: "fixed" | "hug";
    wrap?: boolean;
    flow_reverse?: boolean;
    child_layout?: boolean;
    reverse_z?: boolean;
    min_size?: readonly [number | null, number | null];
    max_size?: readonly [number | null, number | null];
  }

  interface FnxLayoutChild {
    grow?: number;
    absolute?: boolean;
    align_self?: "start" | "center" | "end" | "stretch" | "baseline";
    /** The child's cell in a `grid` parent; absent ⇒ the next free cell. */
    grid?: FnxGridCell;
  }

  /** A kind of change a template can deny its users on a node. */
  type FnxScope =
    | "layer/move"
    | "layer/resize"
    | "layer/rotate"
    | "layer/flip"
    | "layer/crop"
    | "layer/opacity"
    | "layer/blend_mode"
    | "layer/visibility"
    | "layer/clipping"
    | "appearance/adjustments"
    | "appearance/filter"
    | "appearance/effect"
    | "appearance/blur"
    | "appearance/shadow"
    | "appearance/animation"
    | "lifecycle/destroy"
    | "lifecycle/duplicate"
    | "editor/add"
    | "editor/select"
    | "fill/change"
    | "fill/change_type"
    | "stroke/change"
    | "shape/change"
    | "text/edit"
    | "text/character";

  interface FnxEditingRules {
    /** Scopes the node forbids wherever the editing session defers to it. */
    disabled_scopes?: readonly FnxScope[];
    /** Present when the node is a placeholder the template's user fills in. */
    placeholder?: { show_overlay?: boolean; show_button?: boolean };
  }

  type FnxGridTrack =
    | { kind: "fixed"; size: number }
    | { kind: "flex"; fr: number }
    | { kind: "hug" };

  /** The tracks of an `auto_layout={{mode: "grid"}}` frame. */
  interface FnxGridLayout {
    columns: readonly FnxGridTrack[];
    /** Rows the children need beyond these are added as `hug` rows. */
    rows: readonly FnxGridTrack[];
    column_gap?: number;
    row_gap?: number;
  }

  /** 0-based column/row; spans default to 1, alignments to `start`. */
  interface FnxGridCell {
    column: number;
    row: number;
    column_span?: number;
    row_span?: number;
    horizontal?: "start" | "center" | "end";
    vertical?: "start" | "center" | "end";
  }

  interface FnxFontVariation {
    axis: string;
    value: number;
  }

  interface FnxTextStyle {
    font_family: string;
    size_px: number;
    weight: number;
    italic: boolean;
    underline?: boolean;
    strikethrough?: boolean;
    color: FnxColor;
    letter_spacing: number;
    line_height: number;
    line_height_auto_percent?: number;
    font_variations?: readonly FnxFontVariation[];
  }

  interface FnxTextStyleRun {
    start: number;
    end: number;
    style: FnxTextStyle;
  }

  type FnxPathSegment =
    | { op: "move"; to: FnxPoint }
    | { op: "line"; to: FnxPoint }
    | { op: "quad"; ctrl: FnxPoint; to: FnxPoint }
    | { op: "cubic"; ctrl1: FnxPoint; ctrl2: FnxPoint; to: FnxPoint }
    | { op: "close" };

  interface FnxPathData {
    segments: readonly FnxPathSegment[];
    fill_rule?: "non-zero" | "even-odd";
    subpath_rules?: readonly ("non-zero" | "even-odd")[];
  }

  /** `"#RRGGBB"`, `"#RRGGBBAA"` or a token, `"$Collection/Name"`. */
  type FnxPlainColor = `#${string}` | `$${string}`;
  type FnxAlign = "start" | "center" | "end" | "stretch" | "baseline";

  interface FnxNodeProps {
    [attribute: string]: unknown;
    children?: JSX.Element | readonly JSX.Element[];
    /**
     * The node's stable id, a bare ULID. Leave it off an element you add: the
     * load gives the element an id and the next save writes it here.
     */
    id?: string;
    name?: string;
    opacity?: number;
    blend_mode?: FnxBlendMode;
    x?: number;
    y?: number;
    /**
     * The size: `clip_size` on a Frame and `local_size` on every other element
     * (an explicit one wins). `"fill"` takes the parent's free space, or its
     * whole cross side; `"hug"` fits the content.
     */
    width?: number | "fill" | "hug";
    height?: number | "fill" | "hug";
    /** Share of the free space along the parent's `layout`. */
    grow?: number;
    align_self?: FnxAlign;
    /** Out of the parent's `layout`, at its own `x` and `y`. */
    absolute?: boolean;
    /** The color of a shape, or `"none"`. A Frame has `background`. */
    fill?: FnxPlainColor | "none";
    /** Width and color inside the box: `"1 #E5E7EB"`, `"1 $Theme/line"`. */
    border?: string;
    border_top?: string;
    border_right?: string;
    border_bottom?: string;
    border_left?: string;
    /** Width and color centered on the line: `"2 #111827 round"`. */
    stroke?: string;
    transform?: FnxTransform;
    /**
     * Bit-packed node flags (locked = 1<<0, hidden = 1<<1, isolated blend =
     * 1<<2). There is deliberately no `visible`/`locked` boolean attribute —
     * writing one is a silent no-op the engine ignores.
     */
    flags?: number;
    fills?: readonly FnxFill[];
    strokes?: readonly FnxStroke[];
    effects?: readonly FnxShadow[];
    blurs?: readonly FnxBlur[];
    layout_child?: FnxLayoutChild;
    /** What a template's users may change here; absent ⇒ nothing is denied. */
    editing?: FnxEditingRules;
    /** A number, or a token: `"$radius/md"`. */
    corner_radius?: number | string;
    corner_radii?: readonly [number, number, number, number];
    /** iOS-squircle amount, 0..=1. */
    corner_smoothing?: number;
    is_mask?: boolean;
    mask_type?: "alpha" | "vector" | "luminance";
    /** Behavior while an ancestor frame scrolls. */
    scroll_behavior?: "scrolls" | "fixed" | "sticky";
    /**
     * Variable bindings. Readable map form: keys are property names
     * (optionally `name:index`), values are `$Collection/Name` token paths or
     * bare variable ids. The canonical pair-array form also round-trips.
     */
    bindings?:
      | Readonly<Record<string, string>>
      | ReadonlyArray<readonly [Readonly<Record<string, unknown>>, string]>;
    /** Prototype interactions originating from this node. */
    reactions?: ReadonlyArray<Readonly<Record<string, unknown>>>;
    /** Responsive constraints against the parent frame. */
    constraints?: Readonly<Record<string, unknown>>;
    meta?: Readonly<Record<string, unknown>>;
  }

  interface FnxFrameProps extends FnxNodeProps {
    background?: FnxPlainColor | FnxFill;
    /** The flow of the children; the next attributes need it. */
    layout?: "row" | "column" | "grid" | "free";
    gap?: number;
    /** Every side, `[vertical, horizontal]` or `[top, right, bottom, left]`. */
    padding?: number | readonly [number, number] | readonly [number, number, number, number];
    justify?: "start" | "center" | "end" | "between" | "evenly";
    align?: FnxAlign;
    wrap?: boolean;
    /** The axes whose `width` or `height` follow the content. */
    hug?: "width" | "height" | "both";
    min_width?: number;
    min_height?: number;
    max_width?: number;
    max_height?: number;
    background_fills?: readonly FnxFill[];
    clip_size?: FnxSize;
    /** Deprecated coarse toggle; prefer `scroll_direction`. */
    scrollable?: boolean;
    /** Prototype overflow axes (Figma scroll direction). */
    scroll_direction?: "none" | "horizontal" | "vertical" | "both";
    /** Authored initial scroll offset `[x, y]`. */
    scroll_offset?: readonly [number, number];
    /** What the plain layout attributes leave out. */
    auto_layout?: Partial<FnxAutoLayout>;
    grid?: FnxGridLayout;
    explicit_modes?: Readonly<Record<string, string>>;
  }

  /**
   * `<Rect>` / `<Ellipse>` — authoring sugar for a `<Vector>` with generated
   * path geometry. `width`/`height` are required; an explicit `path` is an
   * error (use `<Vector>` for real path data). Simple shapes print back in
   * this form.
   */
  interface FnxShapeSugarProps extends FnxNodeProps {
    width: number;
    height: number;
    /**
     * SVG viewport clip, carried through from the canonical `<Vector>`. The
     * editor writes it only when it equals `[width, height]` — a viewport that
     * would actually crop the shape has no sugar spelling and prints as a
     * `<Vector>` instead.
     */
    local_size?: readonly [number, number];
  }

  interface FnxTextProps extends FnxNodeProps {
    content?: string;
    color?: FnxPlainColor;
    font_size?: number;
    font_weight?: number;
    font_family?: string;
    font_italic?: boolean;
    /** A multiple of the font size. */
    line_height?: number;
    letter_spacing?: number;
    /** A token for the whole text style: `"$Type/Heading"`. */
    typography?: string;
    /** What the attributes above leave out. */
    style?: Partial<FnxTextStyle>;
    style_runs?: readonly FnxTextStyleRun[];
    align?: "left" | "center" | "right" | "justify";
    vertical_align?: "top" | "center" | "bottom";
    auto_resize?: "none" | "width_and_height" | "height";
    local_size?: FnxSize;
    max_lines?: number;
    truncate?: boolean;
    paragraph_spacing?: number;
    paragraph_indent?: number;
  }

  interface FnxTextPathStart {
    /** Zero-based drawable-segment index; `move` commands do not count. */
    segment: number;
    /** Normalized curve parameter in the inclusive range 0..1. */
    position: number;
  }

  interface FnxTextPathProps extends FnxNodeProps {
    path: FnxPathData;
    content: string;
    style?: FnxTextStyle;
    style_runs?: readonly FnxTextStyleRun[];
    start?: FnxTextPathStart;
    alignment?: "start" | "center" | "end";
    direction?: "forward" | "reverse";
    side?: "default" | "flipped";
  }

  interface FnxVectorProps extends FnxNodeProps {
    path?: FnxPathData;
    local_size?: FnxSize;
  }

  interface FnxMediaProps extends FnxNodeProps {
    /**
     * An asset id, or the path of the media file relative to the project
     * root (`"images/photo.png"`). A path stays as written; the file is never
     * copied into `assets/`.
     */
    asset?: string;
    /**
     * `<Image>` and `<Video>`: the file's pixel size. Optional: when it is
     * left out the node's own size stands in, and the engine reads an
     * image's size from its file.
     */
    natural_size?: FnxSize;
    local_size?: FnxSize;
  }

  interface FnxInstanceProps extends FnxNodeProps {
    /** Component NAME (unambiguous) or its 26-character id. */
    component?: string;
    /**
     * Per-instance changes to master descendants. This is an ARRAY of
     * override entries `{ target_path, target_prop, value }` — machine-owned;
     * prefer editing the master or the instance's `prop_values`.
     */
    overrides?: ReadonlyArray<Readonly<Record<string, unknown>>>;
    /** Typed component-prop assignments, keyed by prop id. */
    prop_values?: Readonly<Record<string, unknown>>;
    /** Baked per-instance render data from import — machine-owned. */
    derived?: ReadonlyArray<Readonly<Record<string, unknown>>>;
    local_size?: FnxSize;
  }

  namespace JSX {
    interface Element {}
    interface ElementChildrenAttribute {
      children: {};
    }
  }
}

export function Frame(props: FnxFrameProps): JSX.Element;
export function Rect(props: FnxShapeSugarProps): JSX.Element;
export function Ellipse(props: FnxShapeSugarProps): JSX.Element;
export function Vector(props: FnxVectorProps): JSX.Element;
export function Text(props: FnxTextProps): JSX.Element;
export function TextPath(props: FnxTextPathProps): JSX.Element;
export function Image(props: FnxMediaProps): JSX.Element;
export function Video(props: FnxMediaProps): JSX.Element;
export function Audio(props: FnxMediaProps): JSX.Element;
export function Model3D(props: FnxMediaProps): JSX.Element;
export function Instance(props: FnxInstanceProps): JSX.Element;
export function Boolean(props: FnxNodeProps): JSX.Element;
export function Embed(props: FnxNodeProps): JSX.Element;
export function NodeGraph(props: FnxNodeProps): JSX.Element;
export function AiArtifact(props: FnxNodeProps): JSX.Element;
