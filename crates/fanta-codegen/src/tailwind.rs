//! Tailwind classes for the IR's layout, sizing, position and declarations.
//! Each class belongs to a group, the CSS property it sets, so two members'
//! classes can be compared property by property.

use fanta_doc::{CounterAlign, GridAlign, GridTrack, PrimaryAlign};
use fanta_format::number;

use crate::Target;
use crate::ir::{
    CodeNode, Declaration, Element, FlexLayout, Layout, Pin, Position, Property, Size, Value, px,
    round,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Class {
    pub group: String,
    pub name: String,
}

/// The node's classes, one per group. NativeWind lays out every view as a
/// flex box (a column unless told otherwise), and images and image fills
/// take their fit as a prop there.
pub(crate) fn classes(node: &CodeNode, target: Target) -> Vec<Class> {
    let mut out = Classes(Vec::new());
    for class in &node.mode_classes {
        out.push(&format!("mode {class}"), class.clone());
    }
    let containing = node.positioned_children || matches!(node.element, Element::Raster { .. });
    match &node.position {
        Position::Flow if containing => out.push("position", "relative"),
        Position::Flow => {}
        Position::Absolute { x, y } => {
            out.push("position", "absolute");
            pin(&mut out, x, ["left", "right"], "x");
            pin(&mut out, y, ["top", "bottom"], "y");
        }
    }
    if node.hidden {
        out.push("display", "hidden");
    }
    match &node.layout {
        Layout::None | Layout::Free => {}
        Layout::Flex(flex) => flex_layout(&mut out, flex, node.hidden, target),
        Layout::Grid(grid) => {
            if !node.hidden {
                out.push("display", "grid");
            }
            let tracks = |tracks: &[GridTrack]| {
                tracks
                    .iter()
                    .map(|track| match track {
                        GridTrack::Fixed { size } => px(*size),
                        GridTrack::Flex { fr } => format!("{}fr", number(round(*fr))),
                        GridTrack::Hug => "auto".to_owned(),
                    })
                    .collect::<Vec<_>>()
                    .join("_")
            };
            if !grid.columns.is_empty() {
                out.push(
                    "grid-template-columns",
                    format!("grid-cols-[{}]", tracks(&grid.columns)),
                );
            }
            if !grid.rows.is_empty() {
                out.push(
                    "grid-template-rows",
                    format!("grid-rows-[{}]", tracks(&grid.rows)),
                );
            }
            gaps(&mut out, grid.column_gap, grid.row_gap);
            padding(&mut out, grid.padding);
        }
    }
    if let Some(flex) = &node.flex {
        if flex.grow > 0.0 {
            if flex.grow == 1.0 {
                out.push("flex", "flex-1");
            } else {
                out.push("flex-grow", format!("grow-[{}]", number(round(flex.grow))));
                out.push("flex-basis", "basis-0");
            }
            let min = if flex.row { "min-width" } else { "min-height" };
            let class = if flex.row { "min-w-0" } else { "min-h-0" };
            out.push(min, class);
        } else {
            out.push("flex-shrink", "shrink-0");
        }
        if let Some(align) = flex.align_self {
            out.push("align-self", format!("self-{}", align_keyword(align)));
        }
    }
    if let Some(cell) = &node.grid_cell {
        out.push(
            "grid-column-start",
            format!("col-start-{}", cell.column + 1),
        );
        if cell.column_span > 1 {
            out.push("grid-column-end", format!("col-span-{}", cell.column_span));
        }
        out.push("grid-row-start", format!("row-start-{}", cell.row + 1));
        if cell.row_span > 1 {
            out.push("grid-row-end", format!("row-span-{}", cell.row_span));
        }
        if cell.horizontal != GridAlign::Start {
            out.push(
                "justify-self",
                format!("justify-self-{}", grid_keyword(cell.horizontal)),
            );
        }
        if cell.vertical != GridAlign::Start {
            out.push(
                "align-self",
                format!("self-{}", grid_keyword(cell.vertical)),
            );
        }
    }
    for (axis, size) in node.size.iter().enumerate() {
        let (group, prefix) = if axis == 0 {
            ("width", "w")
        } else {
            ("height", "h")
        };
        match size {
            // The component's own size would win over the parent's stretch.
            Size::Fill if matches!(node.element, Element::Instance(_)) => {
                out.push(group, format!("{prefix}-auto"))
            }
            Size::Auto | Size::Fill => {}
            Size::Hug => out.push(group, format!("{prefix}-fit")),
            Size::Px(value) => out.push(group, format!("{prefix}-[{}]", px(*value))),
            Size::Token(key) => out.push(group, format!("{prefix}-{key}")),
            Size::Css(css) => out.push(group, format!("{prefix}-[{}]", arbitrary(css))),
        }
    }
    for declaration in &node.declarations {
        if target == Target::Native && declaration.property == Property::ObjectFit {
            continue;
        }
        if let Some(class) = declaration_class(declaration) {
            out.push(declaration.property.group(), class);
        }
    }
    if target == Target::Native {
        return out.0;
    }
    if let Some(image) = &node.background_image {
        out.push(
            "background-size",
            match image.size {
                "cover" => "bg-cover".to_owned(),
                "contain" => "bg-contain".to_owned(),
                "auto" => "bg-auto".to_owned(),
                size => format!("bg-[length:{}]", arbitrary(size)),
            },
        );
        out.push("background-position", "bg-center");
        out.push(
            "background-repeat",
            if image.repeat {
                "bg-repeat"
            } else {
                "bg-no-repeat"
            },
        );
    }
    // Preflight caps images at their container's width; the design does not.
    if matches!(node.element, Element::Image { .. }) {
        out.push("max-width", "max-w-none");
    }
    out.0
}

struct Classes(Vec<Class>);

impl Classes {
    /// Adds a class; a later class of the same group replaces the earlier.
    fn push(&mut self, group: &str, name: impl Into<String>) {
        let name = name.into();
        match self.0.iter_mut().find(|class| class.group == group) {
            Some(existing) => existing.name = name,
            None => self.0.push(Class {
                group: group.to_owned(),
                name,
            }),
        }
    }
}

fn pin(out: &mut Classes, pin: &Pin, [start, end]: [&str; 2], axis: &str) {
    let inset = |side: &str, value: f64| {
        if value == 0.0 {
            format!("{side}-0")
        } else {
            format!("{side}-[{}]", px(value))
        }
    };
    match pin {
        Pin::Start(value) => out.push(start, inset(start, *value)),
        Pin::End(value) => out.push(end, inset(end, *value)),
        Pin::Both(first, second) => {
            out.push(start, inset(start, *first));
            out.push(end, inset(end, *second));
        }
        Pin::Center(offset) => {
            let offset = round(*offset);
            let class = if offset == 0.0 {
                format!("{start}-1/2")
            } else if offset > 0.0 {
                format!("{start}-[calc(50%_+_{})]", px(offset))
            } else {
                format!("{start}-[calc(50%_-_{})]", px(-offset))
            };
            out.push(start, class);
            out.push(
                &format!("translate-{axis}"),
                format!("-translate-{axis}-1/2"),
            );
        }
        Pin::Percent(value) => out.push(start, format!("{start}-[{}%]", number(round(*value)))),
    }
}

fn flex_layout(out: &mut Classes, flex: &FlexLayout, hidden: bool, target: Target) {
    if !hidden && target == Target::Web {
        out.push("display", "flex");
    }
    match (flex.row, flex.reverse) {
        (true, false) if target == Target::Native => out.push("flex-direction", "flex-row"),
        (true, false) => {}
        (true, true) => out.push("flex-direction", "flex-row-reverse"),
        (false, false) => out.push("flex-direction", "flex-col"),
        (false, true) => out.push("flex-direction", "flex-col-reverse"),
    }
    if flex.wrap {
        out.push("flex-wrap", "flex-wrap");
    }
    let (column_gap, row_gap) = if flex.row {
        (flex.gap, flex.line_gap)
    } else {
        (flex.line_gap, flex.gap)
    };
    gaps(out, column_gap, row_gap);
    padding(out, flex.padding);
    let justify = match flex.justify {
        PrimaryAlign::Start => None,
        PrimaryAlign::Center => Some("justify-center"),
        PrimaryAlign::End => Some("justify-end"),
        PrimaryAlign::SpaceBetween => Some("justify-between"),
        PrimaryAlign::SpaceEvenly => Some("justify-evenly"),
    };
    if let Some(justify) = justify {
        out.push("justify-content", justify);
    }
    out.push(
        "align-items",
        format!("items-{}", align_keyword(flex.align)),
    );
    if flex.content_between {
        out.push("align-content", "content-between");
    }
    for (axis, (min, max)) in flex.min.iter().zip(&flex.max).enumerate() {
        let (letter, group) = if axis == 0 {
            ("w", "width")
        } else {
            ("h", "height")
        };
        if let Some(min) = min {
            out.push(
                &format!("min-{group}"),
                format!("min-{letter}-[{}]", px(*min)),
            );
        }
        if let Some(max) = max {
            out.push(
                &format!("max-{group}"),
                format!("max-{letter}-[{}]", px(*max)),
            );
        }
    }
}

fn gaps(out: &mut Classes, column: f64, row: f64) {
    if column > 0.0 && column == row {
        out.push("gap", format!("gap-[{}]", px(column)));
        return;
    }
    if column > 0.0 {
        out.push("column-gap", format!("gap-x-[{}]", px(column)));
    }
    if row > 0.0 {
        out.push("row-gap", format!("gap-y-[{}]", px(row)));
    }
}

fn padding(out: &mut Classes, [top, right, bottom, left]: [f64; 4]) {
    if top == right && right == bottom && bottom == left {
        if top > 0.0 {
            out.push("padding", format!("p-[{}]", px(top)));
        }
        return;
    }
    if top == bottom && left == right {
        if left > 0.0 {
            out.push("padding-x", format!("px-[{}]", px(left)));
        }
        if top > 0.0 {
            out.push("padding-y", format!("py-[{}]", px(top)));
        }
        return;
    }
    for (side, value) in [("t", top), ("r", right), ("b", bottom), ("l", left)] {
        if value > 0.0 {
            out.push(
                &format!("padding-{side}"),
                format!("p{side}-[{}]", px(value)),
            );
        }
    }
}

fn align_keyword(align: CounterAlign) -> &'static str {
    match align {
        CounterAlign::Start => "start",
        CounterAlign::Center => "center",
        CounterAlign::End => "end",
        CounterAlign::Stretch => "stretch",
        CounterAlign::Baseline => "baseline",
    }
}

fn grid_keyword(align: GridAlign) -> &'static str {
    match align {
        GridAlign::Start => "start",
        GridAlign::Center => "center",
        GridAlign::End => "end",
    }
}

impl Property {
    /// The CSS property, which names the class group.
    pub fn group(self) -> &'static str {
        match self {
            Self::BackgroundColor => "background-color",
            Self::BackgroundImage => "background-image",
            Self::Background => "background",
            Self::Color => "color",
            Self::FontFamily => "font-family",
            Self::FontSize => "font-size",
            Self::FontWeight => "font-weight",
            Self::LineHeight => "line-height",
            Self::LetterSpacing => "letter-spacing",
            Self::FontStyle => "font-style",
            Self::TextDecoration => "text-decoration-line",
            Self::TextAlign => "text-align",
            Self::WhiteSpace => "white-space",
            Self::LineClamp => "line-clamp",
            Self::FontVariationSettings => "font-variation-settings",
            Self::TextShadow => "text-shadow",
            Self::BorderRadius => "border-radius",
            Self::BorderTopLeftRadius => "border-top-left-radius",
            Self::BorderTopRightRadius => "border-top-right-radius",
            Self::BorderBottomRightRadius => "border-bottom-right-radius",
            Self::BorderBottomLeftRadius => "border-bottom-left-radius",
            Self::BorderWidth => "border-width",
            Self::BorderTopWidth => "border-top-width",
            Self::BorderRightWidth => "border-right-width",
            Self::BorderBottomWidth => "border-bottom-width",
            Self::BorderLeftWidth => "border-left-width",
            Self::BorderColor => "border-color",
            Self::BoxShadow => "box-shadow",
            Self::Opacity => "opacity",
            Self::MixBlendMode => "mix-blend-mode",
            Self::Filter => "filter",
            Self::BackdropFilter => "backdrop-filter",
            Self::Overflow => "overflow",
            Self::ObjectFit => "object-fit",
            Self::Rotate => "rotate",
            Self::Transform => "transform",
            Self::TransformOrigin => "transform-origin",
        }
    }
}

/// The class for one declaration; `None` when its value is empty.
pub(crate) fn declaration_class(declaration: &Declaration) -> Option<String> {
    let (property, value) = (declaration.property, &declaration.value);
    let literal = match value {
        Value::Token(key) => {
            let prefix = match property {
                Property::BackgroundColor => "bg",
                Property::Color | Property::FontSize => "text",
                Property::FontFamily => "font",
                Property::BorderRadius => "rounded",
                Property::BorderWidth | Property::BorderColor => "border",
                Property::Opacity => "opacity",
                _ => return Some(format!("[{}:var(--{key})]", property.group())),
            };
            return Some(format!("{prefix}-{key}"));
        }
        Value::Literal(literal) if literal.is_empty() => return None,
        Value::Literal(literal) => literal.as_str(),
    };
    let value = arbitrary(literal);
    Some(match property {
        Property::BackgroundColor => format!("bg-[{value}]"),
        Property::Color => format!("text-[{value}]"),
        Property::FontFamily => {
            format!("font-['{}']", arbitrary(&literal.replace(['\'', '"'], "")))
        }
        Property::FontSize => format!("text-[{value}]"),
        Property::FontWeight => match literal {
            "100" => "font-thin".to_owned(),
            "200" => "font-extralight".to_owned(),
            "300" => "font-light".to_owned(),
            "400" => "font-normal".to_owned(),
            "500" => "font-medium".to_owned(),
            "600" => "font-semibold".to_owned(),
            "700" => "font-bold".to_owned(),
            "800" => "font-extrabold".to_owned(),
            "900" => "font-black".to_owned(),
            other => format!("font-[{other}]"),
        },
        Property::LineHeight if literal == "normal" => "leading-normal".to_owned(),
        Property::LineHeight => format!("leading-[{value}]"),
        Property::LetterSpacing => format!("tracking-[{value}]"),
        Property::FontStyle => "italic".to_owned(),
        Property::TextDecoration => match literal {
            "underline" => "underline".to_owned(),
            "line-through" => "line-through".to_owned(),
            _ => format!("[text-decoration-line:{value}]"),
        },
        Property::TextAlign => format!("text-{literal}"),
        Property::WhiteSpace => format!("whitespace-{literal}"),
        Property::LineClamp if literal == "truncate" => "truncate".to_owned(),
        Property::LineClamp => format!("line-clamp-{literal}"),
        Property::BorderRadius => format!("rounded-[{value}]"),
        Property::BorderTopLeftRadius => format!("rounded-tl-[{value}]"),
        Property::BorderTopRightRadius => format!("rounded-tr-[{value}]"),
        Property::BorderBottomRightRadius => format!("rounded-br-[{value}]"),
        Property::BorderBottomLeftRadius => format!("rounded-bl-[{value}]"),
        // A `var()` is ambiguous between `border-[…]`'s width and color.
        Property::BorderWidth if literal.starts_with("var(") => format!("border-[length:{value}]"),
        Property::BorderColor if literal.starts_with("var(") => format!("border-[color:{value}]"),
        Property::BorderWidth | Property::BorderColor => format!("border-[{value}]"),
        Property::BorderTopWidth => format!("border-t-[{value}]"),
        Property::BorderRightWidth => format!("border-r-[{value}]"),
        Property::BorderBottomWidth => format!("border-b-[{value}]"),
        Property::BorderLeftWidth => format!("border-l-[{value}]"),
        Property::BoxShadow => format!("shadow-[{value}]"),
        Property::Opacity => format!("opacity-[{value}]"),
        Property::MixBlendMode => format!("mix-blend-{literal}"),
        Property::Filter => match literal
            .strip_prefix("blur(")
            .and_then(|rest| rest.strip_suffix(')'))
        {
            Some(radius) if !radius.contains(' ') => format!("blur-[{radius}]"),
            _ => format!("[filter:{value}]"),
        },
        Property::BackdropFilter => format!("backdrop-blur-[{value}]"),
        Property::Overflow => format!("overflow-{literal}"),
        Property::ObjectFit => format!("object-{literal}"),
        Property::Rotate => format!("rotate-[{value}]"),
        Property::TransformOrigin => format!("origin-{literal}"),
        Property::BackgroundImage
        | Property::Background
        | Property::FontVariationSettings
        | Property::TextShadow
        | Property::Transform => format!("[{}:{value}]", property.group()),
    })
}

/// The class that undoes a group's class, for a pseudo-class state that
/// lacks a property the rest state has.
pub(crate) fn reset(group: &str, node: &CodeNode) -> Option<&'static str> {
    Some(match group {
        "background-color" => "bg-transparent",
        "background-image" => "[background-image:none]",
        "background" => "[background:none]",
        "box-shadow" => "shadow-none",
        "opacity" => "opacity-100",
        "mix-blend-mode" => "mix-blend-normal",
        "filter" => "[filter:none]",
        "backdrop-filter" => "backdrop-blur-none",
        "border-radius" => "rounded-none",
        "border-top-left-radius" => "rounded-tl-none",
        "border-top-right-radius" => "rounded-tr-none",
        "border-bottom-right-radius" => "rounded-br-none",
        "border-bottom-left-radius" => "rounded-bl-none",
        "border-width" => "border-0",
        "border-top-width" => "border-t-0",
        "border-right-width" => "border-r-0",
        "border-bottom-width" => "border-b-0",
        "border-left-width" => "border-l-0",
        "border-color" => "border-transparent",
        "font-style" => "not-italic",
        "text-decoration-line" => "no-underline",
        "overflow" => "overflow-visible",
        "rotate" => "rotate-0",
        "text-shadow" => "[text-shadow:none]",
        "display" => match node.layout {
            Layout::Flex(_) => "flex",
            Layout::Grid(_) => "grid",
            Layout::None | Layout::Free => "block",
        },
        _ => return None,
    })
}

/// A CSS value inside a Tailwind arbitrary value: spaces become `_`, and a
/// literal `_` is escaped.
pub(crate) fn arbitrary(value: &str) -> String {
    value.replace('_', "\\_").replace(' ', "_")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{FlexItem, Layout};
    use fanta_doc::{GridCell, NodeId};

    fn node() -> CodeNode {
        crate::ir::test_node(NodeId::from_u128(1))
    }

    fn names(node: &CodeNode) -> String {
        target_names(node, Target::Web)
    }

    fn target_names(node: &CodeNode, target: Target) -> String {
        classes(node, target)
            .into_iter()
            .map(|class| class.name)
            .collect::<Vec<_>>()
            .join(" ")
    }

    fn flex(row: bool) -> FlexLayout {
        FlexLayout {
            row,
            reverse: false,
            wrap: false,
            gap: 0.0,
            line_gap: 0.0,
            padding: [0.0; 4],
            justify: PrimaryAlign::Start,
            align: CounterAlign::Start,
            content_between: false,
            min: [None, None],
            max: [None, None],
        }
    }

    #[test]
    fn auto_layout_maps_to_flexbox() {
        let cases: Vec<(FlexLayout, &str)> = vec![
            (flex(true), "flex items-start"),
            (
                FlexLayout {
                    gap: 8.0,
                    padding: [12.0, 16.0, 12.0, 16.0],
                    align: CounterAlign::Center,
                    ..flex(true)
                },
                "flex gap-x-[8px] px-[16px] py-[12px] items-center",
            ),
            (
                FlexLayout {
                    gap: 4.0,
                    padding: [8.0; 4],
                    justify: PrimaryAlign::SpaceBetween,
                    align: CounterAlign::Stretch,
                    ..flex(false)
                },
                "flex flex-col gap-y-[4px] p-[8px] justify-between items-stretch",
            ),
            (
                FlexLayout {
                    wrap: true,
                    gap: 6.0,
                    line_gap: 6.0,
                    padding: [1.0, 2.0, 3.0, 4.0],
                    justify: PrimaryAlign::End,
                    reverse: true,
                    content_between: true,
                    min: [Some(40.0), None],
                    max: [None, Some(90.5)],
                    ..flex(true)
                },
                "flex flex-row-reverse flex-wrap gap-[6px] pt-[1px] pr-[2px] pb-[3px] pl-[4px] justify-end items-start content-between min-w-[40px] max-h-[90.5px]",
            ),
        ];
        for (layout, expected) in cases {
            let mut code = node();
            code.layout = Layout::Flex(layout);
            assert_eq!(names(&code), expected);
        }
    }

    /// A React Native view is a column flex box: a row says so, and nothing
    /// sets the display. Images take their fit as a prop.
    #[test]
    fn native_views_name_their_direction() {
        let mut code = node();
        code.layout = Layout::Flex(FlexLayout {
            gap: 8.0,
            ..flex(true)
        });
        assert_eq!(
            target_names(&code, Target::Native),
            "flex-row gap-x-[8px] items-start"
        );
        code.layout = Layout::Flex(flex(false));
        assert_eq!(target_names(&code, Target::Native), "flex-col items-start");

        let mut image = node();
        image.element = Element::Image {
            import: "hero.png".into(),
            alt: String::new(),
        };
        image.declarations.push(Declaration {
            property: Property::ObjectFit,
            value: Value::Literal("cover".into()),
        });
        assert_eq!(names(&image), "object-cover max-w-none");
        assert_eq!(target_names(&image, Target::Native), "");
    }

    #[test]
    fn sizing_and_flex_items() {
        let cases: Vec<([Size; 2], Option<FlexItem>, &str)> = vec![
            ([Size::Px(120.0), Size::Hug], None, "w-[120px] h-fit"),
            (
                [Size::Fill, Size::Px(40.0)],
                Some(FlexItem {
                    grow: 1.0,
                    row: true,
                    align_self: None,
                }),
                "flex-1 min-w-0 h-[40px]",
            ),
            (
                [Size::Px(10.0), Size::Fill],
                Some(FlexItem {
                    grow: 0.0,
                    row: true,
                    align_self: Some(CounterAlign::Stretch),
                }),
                "shrink-0 self-stretch w-[10px]",
            ),
            (
                [Size::Hug, Size::Fill],
                Some(FlexItem {
                    grow: 2.0,
                    row: false,
                    align_self: None,
                }),
                "grow-[2] basis-0 min-h-0 w-fit",
            ),
            (
                [
                    Size::Token("layout-sidebar".into()),
                    Size::Css("50%".into()),
                ],
                None,
                "w-layout-sidebar h-[50%]",
            ),
        ];
        for (size, flex, expected) in cases {
            let mut code = node();
            code.size = size;
            code.flex = flex;
            assert_eq!(names(&code), expected);
        }
    }

    #[test]
    fn constraints_map_to_insets() {
        let cases = [
            (
                Pin::Start(12.0),
                Pin::Start(0.0),
                "absolute left-[12px] top-0",
            ),
            (
                Pin::End(8.0),
                Pin::End(16.5),
                "absolute right-[8px] bottom-[16.5px]",
            ),
            (
                Pin::Both(4.0, 6.0),
                Pin::Center(0.0),
                "absolute left-[4px] right-[6px] top-1/2 -translate-y-1/2",
            ),
            (
                Pin::Center(-10.0),
                Pin::Center(3.0),
                "absolute left-[calc(50%_-_10px)] -translate-x-1/2 top-[calc(50%_+_3px)] -translate-y-1/2",
            ),
            (
                Pin::Percent(25.0),
                Pin::Start(2.0),
                "absolute left-[25%] top-[2px]",
            ),
        ];
        for (x, y, expected) in cases {
            let mut code = node();
            code.position = Position::Absolute { x, y };
            assert_eq!(names(&code), expected);
        }
        let mut parent = node();
        parent.positioned_children = true;
        assert_eq!(names(&parent), "relative");
    }

    #[test]
    fn grid_maps_tracks_and_cells() {
        let mut code = node();
        code.layout = Layout::Grid(crate::ir::GridSpec {
            columns: vec![
                GridTrack::Fixed { size: 120.0 },
                GridTrack::Flex { fr: 1.0 },
                GridTrack::Hug,
            ],
            rows: vec![GridTrack::Hug],
            column_gap: 8.0,
            row_gap: 12.0,
            padding: [0.0; 4],
        });
        assert_eq!(
            names(&code),
            "grid grid-cols-[120px_1fr_auto] grid-rows-[auto] gap-x-[8px] gap-y-[12px]"
        );
        let mut cell = node();
        cell.grid_cell = Some(GridCell {
            column: 1,
            row: 0,
            column_span: 2,
            row_span: 1,
            horizontal: GridAlign::Center,
            vertical: GridAlign::End,
        });
        assert_eq!(
            names(&cell),
            "col-start-2 col-span-2 row-start-1 justify-self-center self-end"
        );
    }

    #[test]
    fn paint_declarations_map_to_classes() {
        let literal = |property, value: &str| Declaration {
            property,
            value: Value::Literal(value.to_owned()),
        };
        let token = |property, key: &str| Declaration {
            property,
            value: Value::Token(key.to_owned()),
        };
        let cases = [
            (
                literal(Property::BackgroundColor, "#AABBCC"),
                "bg-[#AABBCC]",
            ),
            (
                literal(Property::BackgroundColor, "rgba(0, 0, 0, 0.500)"),
                "bg-[rgba(0,_0,_0,_0.500)]",
            ),
            (
                token(Property::BackgroundColor, "theme-primary"),
                "bg-theme-primary",
            ),
            (token(Property::Color, "theme-ink"), "text-theme-ink"),
            (
                token(Property::BorderRadius, "radius-md"),
                "rounded-radius-md",
            ),
            (token(Property::FontFamily, "type-body"), "font-type-body"),
            (token(Property::FontSize, "type-body"), "text-type-body"),
            (literal(Property::BorderRadius, "12px"), "rounded-[12px]"),
            (
                literal(Property::BorderTopLeftRadius, "4px"),
                "rounded-tl-[4px]",
            ),
            (
                literal(
                    Property::BoxShadow,
                    "inset 0 0 0 1px #E5E7EB, 0px 4px 8px 0px rgba(0, 0, 0, 0.250)",
                ),
                "shadow-[inset_0_0_0_1px_#E5E7EB,_0px_4px_8px_0px_rgba(0,_0,_0,_0.250)]",
            ),
            (
                literal(
                    Property::BackgroundImage,
                    "linear-gradient(90deg, #FF0000 0%, #0000FF 100%)",
                ),
                "[background-image:linear-gradient(90deg,_#FF0000_0%,_#0000FF_100%)]",
            ),
            (literal(Property::Opacity, "0.5"), "opacity-[0.5]"),
            (
                literal(Property::MixBlendMode, "multiply"),
                "mix-blend-multiply",
            ),
            (literal(Property::Filter, "blur(4px)"), "blur-[4px]"),
            (
                literal(
                    Property::Filter,
                    "blur(2px) drop-shadow(0px 1px 2px #000000)",
                ),
                "[filter:blur(2px)_drop-shadow(0px_1px_2px_#000000)]",
            ),
            (
                literal(Property::BackdropFilter, "8px"),
                "backdrop-blur-[8px]",
            ),
            (
                literal(Property::FontFamily, "Source Sans 3"),
                "font-['Source_Sans_3']",
            ),
            (literal(Property::FontSize, "16px"), "text-[16px]"),
            (literal(Property::FontWeight, "700"), "font-bold"),
            (literal(Property::FontWeight, "550"), "font-[550]"),
            (literal(Property::LineHeight, "1.5"), "leading-[1.5]"),
            (literal(Property::LineHeight, "normal"), "leading-normal"),
            (
                literal(Property::LetterSpacing, "-0.2px"),
                "tracking-[-0.2px]",
            ),
            (
                literal(Property::TextDecoration, "underline line-through"),
                "[text-decoration-line:underline_line-through]",
            ),
            (literal(Property::LineClamp, "truncate"), "truncate"),
            (literal(Property::LineClamp, "3"), "line-clamp-3"),
            (literal(Property::Rotate, "45deg"), "rotate-[45deg]"),
            (
                literal(Property::Transform, "matrix(1,0,0,-1,0,0)"),
                "[transform:matrix(1,0,0,-1,0,0)]",
            ),
            (token(Property::BoxShadow, "x"), "[box-shadow:var(--x)]"),
            (literal(Property::BorderWidth, "1px"), "border-[1px]"),
            (
                literal(Property::BorderWidth, "var(--theme-stroke)"),
                "border-[length:var(--theme-stroke)]",
            ),
            (token(Property::BorderWidth, "theme-stroke"), "border-theme-stroke"),
            (literal(Property::BorderTopWidth, "2px"), "border-t-[2px]"),
            (literal(Property::BorderColor, "#E5E7EB"), "border-[#E5E7EB]"),
            (
                literal(Property::BorderColor, "var(--theme-line)"),
                "border-[color:var(--theme-line)]",
            ),
            (token(Property::BorderColor, "theme-line"), "border-theme-line"),
        ];
        for (declaration, expected) in cases {
            assert_eq!(
                declaration_class(&declaration).as_deref(),
                Some(expected),
                "{declaration:?}"
            );
        }
        assert_eq!(arbitrary("a_b c"), "a\\_b_c");
    }
}
