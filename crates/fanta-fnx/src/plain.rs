//! Plain attributes: the everyday part of a node's layout and style with one
//! value per attribute, `gap={8} background="$Theme/surface"`, in place of the
//! JSON of the document's structs.
//!
//! Sugar like the rest of [`crate::sugar`]: parsing folds it into the canonical
//! attributes, printing spells it only where folding gives back exactly the
//! same value, and nothing else ever sees it. The names are those of the FSS
//! properties (`fanta_doc::StyleProperty`, spec 0017), so a rule can say what
//! an attribute says.
//!
//! What a plain attribute cannot say stays in the JSON attribute beside it: a
//! `style={{…}}` next to `font_size={14}` gives the keys `font_size` does not.

use crate::convert::FnxError;
use crate::model::FnxElement;
use serde_json::{Map, Value, json};

pub(crate) const LAYOUT: &[&str] = &[
    "layout",
    "gap",
    "padding",
    "justify",
    "align",
    "wrap",
    "hug",
    "min_width",
    "min_height",
    "max_width",
    "max_height",
];
const CHILD: &[&str] = &["grow", "align_self", "absolute"];
const PAINT: &[&str] = &["background", "fill"];
pub(crate) const BORDER: &[&str] = &[
    "border",
    "border_top",
    "border_right",
    "border_bottom",
    "border_left",
    "stroke",
];
const TEXT: &[&str] = &[
    "color",
    "font_family",
    "font_size",
    "font_weight",
    "font_italic",
    "line_height",
    "letter_spacing",
    "typography",
];
const RADIUS: &[&str] = &["corner_radius"];

/// The text keys with the field of the canonical `style` each one sets.
const TEXT_FIELDS: [(&str, &str); 6] = [
    ("font_family", "font_family"),
    ("font_size", "size_px"),
    ("font_weight", "weight"),
    ("font_italic", "italic"),
    ("line_height", "line_height"),
    ("letter_spacing", "letter_spacing"),
];
const LIMITS: [(&str, &str, usize); 4] = [
    ("min_width", "min_size", 0),
    ("min_height", "min_size", 1),
    ("max_width", "max_size", 0),
    ("max_height", "max_size", 1),
];
const JUSTIFY: [(&str, &str); 5] = [
    ("start", "start"),
    ("center", "center"),
    ("end", "end"),
    ("between", "space_between"),
    ("evenly", "space_evenly"),
];
const SIDES: [&str; 4] = ["border_top", "border_right", "border_bottom", "border_left"];

/// A token's own color is drawn; this stands in the document until it resolves.
fn unresolved() -> Value {
    json!({ "r": 0, "g": 0, "b": 0, "a": 255 })
}

/// The defaults the document writes out for each struct, pinned to `fanta-doc`
/// by `plain_templates_match_the_document`.
pub(crate) fn layout_defaults() -> Value {
    json!({
        "child_layout": true, "counter_align": "start", "counter_sizing": "fixed",
        "counter_spacing": 0.0, "flow_reverse": false, "mode": "horizontal",
        "padding": [0.0, 0.0, 0.0, 0.0], "primary_align": "start", "primary_sizing": "fixed",
        "reverse_z": false, "spacing": 0.0, "wrap": false,
    })
}

pub(crate) fn text_defaults() -> Value {
    json!({
        "color": unresolved(), "font_family": "Inter", "italic": false, "letter_spacing": 0.0,
        "line_height": 1.2, "size_px": 16.0, "weight": 400,
    })
}

pub(crate) fn stroke_defaults() -> Value {
    json!({
        "align": "center", "cap": "butt", "dash": [], "join": "miter", "miter_limit": 4.0,
        "paint": solid(unresolved()), "width": 1.0,
    })
}

fn solid(color: Value) -> Value {
    json!({ "kind": "solid", "color": color })
}

// ---------------------------------------------------------------------------
// Parse side
// ---------------------------------------------------------------------------

/// Fold the plain attributes of the whole subtree into canonical ones. Runs
/// after the size sugar, whose `clip_size` says which axes have a length, and
/// before references resolve, since a `$token` here becomes a binding.
pub(crate) fn desugar_plain(el: &mut FnxElement) -> Result<(), FnxError> {
    fold(el, None)
}

fn fold(el: &mut FnxElement, parent_mode: Option<&str>) -> Result<(), FnxError> {
    let address = address(el);
    let fail = |message: String| FnxError::Parse(format!("{message} on {address}"));
    let [width, height] = fold_lengths(el, parent_mode).map_err(fail)?;
    fold_child(el).map_err(fail)?;
    fold_layout(el, [width, height]).map_err(fail)?;
    fold_paint(el).map_err(fail)?;
    fold_border(el).map_err(fail)?;
    fold_text(el).map_err(fail)?;
    fold_radius(el).map_err(fail)?;
    let mode = el
        .attrs
        .get("auto_layout")
        .and_then(|layout| layout.get("mode"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    for child in &mut el.children {
        fold(child, mode.as_deref())?;
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
enum Length {
    /// The source says nothing, or gives a number.
    Plain,
    Fill,
    Hug,
}

type Folded<T = ()> = Result<T, String>;

/// `width="fill"` and `width="hug"`.
fn fold_lengths(el: &mut FnxElement, parent_mode: Option<&str>) -> Folded<[Length; 2]> {
    let mut lengths = [Length::Plain; 2];
    for (axis, key) in ["width", "height"].into_iter().enumerate() {
        let Some(text) = el.attrs.get(key).and_then(Value::as_str) else {
            continue;
        };
        lengths[axis] = match text {
            "fill" => Length::Fill,
            "hug" => Length::Hug,
            other => {
                return Err(format!(
                    "`{key}` takes a number, \"fill\" or \"hug\", not {other:?}"
                ));
            }
        };
        el.attrs.remove(key);
        if lengths[axis] != Length::Fill {
            continue;
        }
        let Some(mode) = parent_mode else {
            return Err(format!("`{key}=\"fill\"` needs a parent with a `layout`"));
        };
        // A grid's primary axis is its width, as for a row.
        if (axis == 0) == (mode != "vertical") {
            el.attrs.entry("grow".to_owned()).or_insert(json!(1));
        } else {
            el.attrs
                .entry("align_self".to_owned())
                .or_insert(json!("stretch"));
        }
        if axis == 0 && el.tag == "Text" {
            el.attrs
                .entry("auto_resize".to_owned())
                .or_insert(json!("height"));
        }
    }
    // The stated length of the other axis would be lost: a size has both.
    let size = if el.tag == "Frame" {
        "clip_size"
    } else {
        "local_size"
    };
    if lengths.contains(&Length::Fill) && el.tag != "Vector" && !el.attrs.contains_key(size) {
        let stated = ["width", "height"].map(|key| el.attrs.get(key).and_then(Value::as_f64));
        if stated.iter().any(Option::is_some) || lengths == [Length::Fill; 2] {
            let filled = stated.map(|length| length.unwrap_or(1.0));
            el.attrs.insert(size.to_owned(), json!(filled));
            el.attrs.remove("width");
            el.attrs.remove("height");
        }
    }
    Ok(lengths)
}

fn fold_child(el: &mut FnxElement) -> Folded {
    if !has(el, CHILD) {
        return Ok(());
    }
    let mut child = take_object(el, "layout_child")?;
    if let Some(grow) = take_number(el, "grow")? {
        child.insert("grow".into(), json!(grow));
    }
    if let Some(align) = take_word(el, "align_self")? {
        child.insert(
            "align_self".into(),
            json!(counter_align("align_self", &align)?),
        );
    }
    if take_flag(el, "absolute")? == Some(true) {
        child.insert("absolute".into(), json!(true));
    }
    el.attrs.insert("layout_child".into(), Value::Object(child));
    Ok(())
}

fn fold_layout(el: &mut FnxElement, lengths: [Length; 2]) -> Folded {
    // `align` is also how a Text aligns its lines.
    if el.tag != "Frame" || !(has(el, LAYOUT) || lengths != [Length::Plain; 2]) {
        return Ok(());
    }
    let mode = take_word(el, "layout")?;
    let mode = match mode.as_deref() {
        Some("row" | "horizontal") => Some("horizontal"),
        Some("column" | "vertical") => Some("vertical"),
        Some("grid") => Some("grid"),
        Some("free" | "none") => return Ok(()),
        Some(other) => {
            return Err(format!(
                "`layout` is \"row\", \"column\", \"grid\" or \"free\", not {other:?}"
            ));
        }
        None => None,
    };
    let json_layout = el.attrs.get("auto_layout").is_some_and(Value::is_object);
    if mode.is_none() && !json_layout {
        if let Some(name) = LAYOUT.iter().find(|name| el.attrs.contains_key(**name)) {
            return Err(format!("`{name}` needs a `layout`, \"row\" or \"column\","));
        }
        // A box without a layout that only fills its parent.
        return Ok(());
    }
    let rest = take_object(el, "auto_layout")?;
    let sizing_stated = ["primary_sizing", "counter_sizing"].map(|key| rest.contains_key(key));
    let mut layout = over(layout_defaults(), rest);
    if let Some(mode) = mode {
        layout.insert("mode".into(), json!(mode));
    }
    if let Some(gap) = take_number(el, "gap")? {
        layout.insert("spacing".into(), json!(gap));
    }
    if let Some(padding) = el.attrs.remove("padding") {
        layout.insert("padding".into(), json!(sides(&padding)?));
    }
    if let Some(justify) = take_word(el, "justify")? {
        let word = css_word(&justify);
        let (_, value) = JUSTIFY
            .iter()
            .find(|(plain, full)| *plain == word || full.replace('_', "-") == word || *full == word)
            .ok_or_else(|| {
                format!("`justify` is start, center, end, between or evenly, not {justify:?}")
            })?;
        layout.insert("primary_align".into(), json!(value));
    }
    if let Some(align) = take_word(el, "align")? {
        layout.insert(
            "counter_align".into(),
            json!(counter_align("align", &align)?),
        );
    }
    if let Some(wrap) = take_flag(el, "wrap")? {
        layout.insert("wrap".into(), json!(wrap));
    }
    for (plain, key, axis) in LIMITS {
        if let Some(limit) = take_number(el, plain)? {
            let limits = layout.entry(key).or_insert_with(|| json!([null, null]));
            if let Some(slot) = limits.get_mut(axis) {
                *slot = json!(limit);
            }
        }
    }
    let hug = take_word(el, "hug")?.unwrap_or_default();
    if let Some(other) = hug
        .split_whitespace()
        .find(|word| !["width", "height", "both"].contains(word))
    {
        return Err(format!(
            "`hug` is \"width\", \"height\" or \"both\", not {other:?}"
        ));
    }
    let horizontal = layout.get("mode").and_then(Value::as_str) != Some("vertical");
    let sized = ["clip_size", "local_size"]
        .iter()
        .any(|key| el.attrs.contains_key(*key));
    for (axis, name) in ["width", "height"].into_iter().enumerate() {
        let primary = (axis == 0) == horizontal;
        let key = if primary {
            "primary_sizing"
        } else {
            "counter_sizing"
        };
        if lengths[axis] == Length::Hug
            || hug
                .split_whitespace()
                .any(|word| word == name || word == "both")
        {
            layout.insert(key.into(), json!("hug"));
        } else if !sizing_stated[usize::from(!primary)]
            && lengths[axis] != Length::Fill
            && !sized
            && !el.attrs.contains_key(name)
        {
            // An axis nothing is said about fits its content, which the project
            // reader decides.
            layout.remove(key);
        }
    }
    el.attrs.insert("auto_layout".into(), Value::Object(layout));
    Ok(())
}

fn fold_paint(el: &mut FnxElement) -> Folded {
    let (names, key): (&[&str], _) = match el.tag.as_str() {
        "Frame" => (&["background", "fill"], "background"),
        "Vector" | "Boolean" => (&["fill"], "fills"),
        _ => return Ok(()),
    };
    for name in names {
        // `background={{"kind": …}}` is the canonical form.
        let Some(text) = el.attrs.get(*name).and_then(color_word) else {
            continue;
        };
        el.attrs.remove(*name);
        let paint = match text.trim() {
            "none" | "transparent" => None,
            text => {
                let (token, color) = token_and_color(text)?;
                if let Some(token) = token {
                    bind(el, "fill_color", token)?;
                }
                Some(solid(color))
            }
        };
        match (key, paint) {
            ("fills", paint) => {
                el.attrs
                    .insert(key.into(), json!(paint.into_iter().collect::<Vec<_>>()));
            }
            (key, Some(paint)) => {
                el.attrs.insert(key.into(), paint);
            }
            _ => {}
        }
    }
    Ok(())
}

/// `border="1 $Theme/line"` is inside the box, as on the web; `stroke="2 #111
/// round"` is centered on the line, as icons are drawn.
fn fold_border(el: &mut FnxElement) -> Folded {
    if !matches!(el.tag.as_str(), "Frame" | "Vector" | "Boolean") {
        return Ok(());
    }
    let mut stroke = None;
    for name in BORDER {
        let Some(text) = el
            .attrs
            .get(*name)
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            continue;
        };
        el.attrs.remove(*name);
        if text.trim() == "none" {
            el.attrs.insert("strokes".into(), json!([]));
            return Ok(());
        }
        let round = text.trim().strip_suffix(" round");
        let mut rest = round.unwrap_or(text.trim()).trim();
        let mut width = 1.0;
        if let Some((first, after)) = rest.split_once(' ')
            && let Ok(number) = first.trim_end_matches("px").parse::<f64>()
        {
            width = number;
            rest = after.trim_start().trim_start_matches("solid ").trim();
        }
        let (token, color) = token_and_color(rest)?;
        if let Some(token) = token {
            bind(el, "stroke_color", token)?;
        }
        let mut next = over(stroke_defaults(), Map::new());
        next.insert("width".into(), json!(width));
        next.insert("paint".into(), solid(color));
        if *name != "stroke" {
            next.insert("align".into(), json!("inside"));
        }
        if round.is_some() {
            next.insert("cap".into(), json!("round"));
            next.insert("join".into(), json!("round"));
        }
        if let Some(side) = SIDES.iter().position(|side| side == name) {
            let mut widths = [0.0; 4];
            widths[side] = width;
            next.insert("per_side".into(), json!(widths));
        }
        if stroke.replace(next).is_some() {
            return Err("give one border or stroke; several sides take `strokes`".to_owned());
        }
    }
    if let Some(stroke) = stroke {
        if el.attrs.contains_key("strokes") {
            return Err("a border and `strokes` say the same thing twice".to_owned());
        }
        el.attrs.insert("strokes".into(), json!([stroke]));
    }
    Ok(())
}

fn fold_text(el: &mut FnxElement) -> Folded {
    if !matches!(el.tag.as_str(), "Text" | "TextPath") || !has(el, TEXT) {
        return Ok(());
    }
    let mut style = over(text_defaults(), take_object(el, "style")?);
    if let Some(color) = el.attrs.remove("color") {
        let color = color_word(&color).ok_or_else(|| format!("`color` cannot be {color}"))?;
        let (token, color) = token_and_color(&color)?;
        if let Some(token) = token {
            bind(el, "fill_color", token)?;
        }
        style.insert("color".into(), color);
    }
    if let Some(token) = take_word(el, "typography")? {
        if !token.starts_with('$') {
            return Err(format!(
                "`typography` is a \"$Collection/Name\" token, not {token:?}"
            ));
        }
        bind(el, "text_style", token)?;
    }
    for (plain, key) in TEXT_FIELDS {
        let Some(value) = el.attrs.remove(plain) else {
            continue;
        };
        let value = match (plain, value.as_f64()) {
            ("font_family", _) if value.is_string() => value,
            ("font_italic", _) if value.is_boolean() => value,
            ("font_weight", Some(weight)) => json!(weight as u64),
            ("line_height", Some(number)) if number > 10.0 => {
                return Err(format!(
                    "`line_height` is a multiple of the font size, `line_height={{1.5}}`, not {value}"
                ));
            }
            ("font_size" | "line_height" | "letter_spacing", Some(number)) => json!(number),
            _ => return Err(format!("`{plain}` cannot be {value}")),
        };
        style.insert(key.into(), value);
    }
    el.attrs.insert("style".into(), Value::Object(style));
    Ok(())
}

/// `corner_radius="$radius/md 8"`; a number is the canonical form.
fn fold_radius(el: &mut FnxElement) -> Folded {
    let Some(text) = el
        .attrs
        .get("corner_radius")
        .and_then(Value::as_str)
        .map(str::to_owned)
    else {
        return Ok(());
    };
    el.attrs.remove("corner_radius");
    let (token, radius) = match text.rsplit_once(' ') {
        Some((token, number)) if number.parse::<f64>().is_ok() => {
            (token.trim(), number.parse().ok())
        }
        _ => (text.trim(), None::<f64>),
    };
    if !token.starts_with('$') {
        return Err(format!(
            "`corner_radius` is a number or a \"$Collection/Name\" token, not {text:?}"
        ));
    }
    bind(el, "corner_radius", token.to_owned())?;
    if let Some(radius) = radius {
        el.attrs.insert("corner_radius".into(), json!(radius));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Print side
// ---------------------------------------------------------------------------

struct Group {
    plain: &'static [&'static str],
    /// The canonical attributes the group reads and writes.
    canonical: &'static [&'static str],
    spell: fn(&mut FnxElement) -> Option<()>,
}

const GROUPS: [Group; 6] = [
    Group {
        plain: LAYOUT,
        canonical: &["auto_layout", "clip_size", "local_size"],
        spell: spell_layout,
    },
    Group {
        plain: CHILD,
        canonical: &["layout_child"],
        spell: spell_child,
    },
    Group {
        plain: PAINT,
        canonical: &["background", "fills", "bindings"],
        spell: spell_paint,
    },
    Group {
        plain: BORDER,
        canonical: &["strokes", "bindings"],
        spell: spell_border,
    },
    Group {
        plain: TEXT,
        canonical: &["style", "bindings"],
        spell: spell_text,
    },
    Group {
        plain: RADIUS,
        canonical: &["corner_radius", "bindings"],
        spell: spell_radius,
    },
];

/// Spell a whole subtree to print it: plain attributes, and a size as `width`
/// and `height`.
pub(crate) fn sugar_tree(el: &mut FnxElement) {
    sugar_plain(el, |_| true);
    spell_size(el);
    for child in &mut el.children {
        sugar_tree(child);
    }
}

/// The inverse of the size sugar, which makes floats of both lengths.
fn spell_size(el: &mut FnxElement) {
    let key = match el.tag.as_str() {
        "Frame" => "clip_size",
        // Their `local_size` is a clip, and the shapes' own `width` is geometry.
        "Vector" | "Rect" | "Ellipse" => return,
        _ => "local_size",
    };
    if has(el, &["width", "height"]) {
        return;
    }
    let size = el
        .attrs
        .get(key)
        .and_then(Value::as_array)
        .and_then(|size| match size.as_slice() {
            [width, height] => Some([width.as_f64()?, height.as_f64()?]),
            _ => None,
        });
    if let Some([width, height]) = size
        && el.attrs.get(key) == Some(&json!([width, height]))
    {
        el.attrs.remove(key);
        el.attrs.insert("width".into(), short(width));
        el.attrs.insert("height".into(), short(height));
    }
}

/// Spell one element with plain attributes, group by group, wherever folding
/// them gives back exactly what it had. `wanted` picks the groups: all of them
/// to print, those its author used to patch a tag. References must already be
/// spelled by name.
pub(crate) fn sugar_plain(el: &mut FnxElement, wanted: impl Fn(&[&str]) -> bool) {
    for group in GROUPS {
        if !wanted(group.plain) {
            continue;
        }
        let part = |from: &FnxElement, keys: &[&str]| {
            // By now a shape may carry its shorthand tag.
            let mut part = FnxElement::new(match from.tag.as_str() {
                "Rect" | "Ellipse" => "Vector",
                tag => tag,
            });
            for key in keys {
                if let Some(value) = from.attrs.get(*key) {
                    part.attrs.insert((*key).to_owned(), value.clone());
                }
            }
            part
        };
        let before = part(el, group.canonical);
        let mut spelled = before.clone();
        if (group.spell)(&mut spelled).is_none() {
            continue;
        }
        let mut folded = spelled.clone();
        if fold(&mut folded, None).is_err()
            || folded.attrs.len() != before.attrs.len()
            || !folded.attrs.iter().all(|(key, value)| {
                before
                    .attrs
                    .get(key)
                    .is_some_and(|stored| identical(value, stored))
            })
        {
            continue;
        }
        for key in group.canonical {
            el.attrs.remove(*key);
        }
        el.attrs.extend(spelled.attrs);
    }
}

/// The plain attributes an element of this tag takes.
pub fn plain_attributes(tag: &str) -> impl Iterator<Item = &'static str> {
    let (frame, shape, text) = match tag {
        "Frame" => (true, false, false),
        "Vector" | "Boolean" => (false, true, false),
        "Text" | "TextPath" => (false, false, true),
        _ => (false, false, false),
    };
    let groups: [(bool, &'static [&'static str]); 7] = [
        (true, CHILD),
        // A path has no size of its own to set.
        (tag != "Vector", &["width", "height"]),
        (frame, LAYOUT),
        (frame, &["background"]),
        (shape, &["fill"]),
        (frame || shape, BORDER),
        (text, TEXT),
    ];
    groups
        .into_iter()
        .filter(|(applies, _)| *applies)
        .flat_map(|(_, names)| names.iter().copied())
}

/// Whether an attribute of a tag is a plain one; `text` is whether its value
/// is a string, which tells `background="#FFF"` from its canonical namesake.
pub(crate) fn is_plain(tag: &str, key: &str, text: bool) -> bool {
    match key {
        "align" => tag == "Frame",
        "background" | "corner_radius" => text,
        key => GROUPS.iter().any(|group| group.plain.contains(&key)),
    }
}

/// Whether an attribute can hold a `$Collection/Name` token.
pub(crate) fn takes_token(key: &str) -> bool {
    matches!(key, "color" | "typography" | "corner_radius")
        || PAINT.contains(&key)
        || BORDER.contains(&key)
}

fn spell_layout(el: &mut FnxElement) -> Option<()> {
    let layout = el.attrs.remove("auto_layout")?;
    let mut rest = layout.as_object()?.clone();
    let horizontal = match rest.remove("mode")?.as_str()? {
        "horizontal" => {
            el.attrs.insert("layout".into(), json!("row"));
            true
        }
        "vertical" => {
            el.attrs.insert("layout".into(), json!("column"));
            false
        }
        "grid" => {
            el.attrs.insert("layout".into(), json!("grid"));
            true
        }
        _ => return None,
    };
    if let Some(gap) = rest.remove("spacing")?.as_f64().filter(|gap| *gap != 0.0) {
        el.attrs.insert("gap".into(), short(gap));
    }
    let padding: Vec<f64> = rest
        .remove("padding")?
        .as_array()?
        .iter()
        .map(Value::as_f64)
        .collect::<Option<_>>()?;
    let [top, right, bottom, left] = padding.try_into().ok()?;
    if [top, right, bottom, left] != [0.0; 4] {
        let padding = if [right, bottom, left] == [top; 3] {
            short(top)
        } else if top == bottom && left == right {
            json!([short(top), short(right)])
        } else {
            json!([short(top), short(right), short(bottom), short(left)])
        };
        el.attrs.insert("padding".into(), padding);
    }
    let justify = rest.remove("primary_align")?;
    let (justify, _) = JUSTIFY
        .iter()
        .find(|(_, full)| justify.as_str() == Some(full))?;
    if *justify != "start" {
        el.attrs.insert("justify".into(), json!(justify));
    }
    let align = rest.remove("counter_align")?;
    if align.as_str()? != "start" {
        el.attrs.insert("align".into(), align);
    }
    if rest.remove("wrap")?.as_bool()? {
        el.attrs.insert("wrap".into(), json!(true));
    }
    for (plain, key, axis) in LIMITS {
        if let Some(limit) = rest
            .get(key)
            .and_then(|limits| limits.get(axis))
            .and_then(Value::as_f64)
        {
            el.attrs.insert(plain.into(), short(limit));
        }
    }
    rest.remove("min_size");
    rest.remove("max_size");
    let hugs = ["primary_sizing", "counter_sizing"]
        .map(|key| rest.remove(key).map(|value| value == json!("hug")));
    let [primary, counter] = hugs;
    let [width, height] = if horizontal {
        [primary?, counter?]
    } else {
        [counter?, primary?]
    };
    let hug = match (width, height) {
        (true, true) => Some("both"),
        (true, false) => Some("width"),
        (false, true) => Some("height"),
        (false, false) => None,
    };
    if let Some(hug) = hug {
        el.attrs.insert("hug".into(), json!(hug));
    }
    keep_rest(el, "auto_layout", rest, layout_defaults());
    Some(())
}

fn spell_child(el: &mut FnxElement) -> Option<()> {
    let child = el.attrs.remove("layout_child")?;
    let mut rest = child.as_object()?.clone();
    if let Some(grow) = rest.remove("grow") {
        el.attrs.insert("grow".into(), short(grow.as_f64()?));
    }
    if let Some(align) = rest.remove("align_self") {
        el.attrs.insert("align_self".into(), align);
    }
    if let Some(absolute) = rest.remove("absolute") {
        el.attrs.insert("absolute".into(), absolute);
    }
    if !rest.is_empty() {
        el.attrs.insert("layout_child".into(), Value::Object(rest));
    }
    Some(())
}

fn spell_paint(el: &mut FnxElement) -> Option<()> {
    let (plain, paint) = if el.tag == "Frame" {
        ("background", el.attrs.remove("background")?)
    } else {
        let fills = el.attrs.remove("fills")?;
        match fills.as_array()?.as_slice() {
            [] => {
                el.attrs.insert("fill".into(), json!("none"));
                return Some(());
            }
            [paint] => ("fill", paint.clone()),
            _ => return None,
        }
    };
    let text = paint_text(el, &paint, "fill_color")?;
    el.attrs.insert(plain.into(), json!(text));
    Some(())
}

fn spell_border(el: &mut FnxElement) -> Option<()> {
    let strokes = el.attrs.remove("strokes")?;
    let [stroke] = strokes.as_array()?.as_slice() else {
        return None;
    };
    let width = stroke.get("width")?.as_f64()?;
    let round = stroke.get("cap")? == "round";
    let sides = stroke.get("per_side").and_then(Value::as_array);
    let name = match (stroke.get("align")?.as_str()?, sides) {
        ("center", None) => "stroke",
        ("inside", None) => "border",
        ("inside", Some(sides)) => {
            SIDES[sides.iter().position(|side| side.as_f64() != Some(0.0))?]
        }
        _ => return None,
    };
    let paint = paint_text(el, stroke.get("paint")?, "stroke_color")?;
    let round = if round { " round" } else { "" };
    el.attrs
        .insert(name.into(), json!(format!("{width} {paint}{round}")));
    Some(())
}

fn spell_text(el: &mut FnxElement) -> Option<()> {
    let style = el.attrs.remove("style")?;
    let mut rest = style.as_object()?.clone();
    let defaults = text_defaults();
    let color = rest.remove("color")?;
    let token = unbind(el, "fill_color");
    if token.is_some() || color != unresolved() {
        el.attrs
            .insert("color".into(), json!(token_text(token, &color)?));
    }
    if let Some(token) = unbind(el, "text_style") {
        el.attrs.insert("typography".into(), json!(token));
    }
    for (plain, key) in TEXT_FIELDS {
        let value = rest.remove(key)?;
        if defaults.get(key) != Some(&value) {
            let value = match (plain, value.as_f64()) {
                ("font_weight", _) | (_, None) => value,
                (_, Some(number)) => short(number),
            };
            el.attrs.insert(plain.into(), value);
        }
    }
    // The defaults said nothing, and neither would the element.
    if !has(el, TEXT) {
        el.attrs.insert("font_size".into(), json!(16));
    }
    keep_rest(el, "style", rest, defaults);
    Some(())
}

fn spell_radius(el: &mut FnxElement) -> Option<()> {
    let token = unbind(el, "corner_radius")?;
    let text = match el.attrs.remove("corner_radius") {
        Some(radius) => format!("{token} {}", radius.as_f64()?),
        None => token,
    };
    el.attrs.insert("corner_radius".into(), json!(text));
    Some(())
}

/// What the plain attributes do not say, when it is not a default.
fn keep_rest(el: &mut FnxElement, key: &str, mut rest: Map<String, Value>, defaults: Value) {
    rest.retain(|key, value| defaults.get(key.as_str()) != Some(value));
    if !rest.is_empty() {
        el.attrs.insert(key.to_owned(), Value::Object(rest));
    }
}

fn paint_text(el: &mut FnxElement, paint: &Value, property: &str) -> Option<String> {
    let color = paint.get("color")?;
    if *paint != solid(color.clone()) {
        return None;
    }
    let token = unbind(el, property);
    token_text(token, color)
}

/// `$Theme/surface`, with the color the document holds meanwhile when it is
/// not the stand-in.
fn token_text(token: Option<String>, color: &Value) -> Option<String> {
    let hex = crate::color::color_obj_to_hex(color.as_object()?)?;
    Some(match token {
        Some(token) if *color == unresolved() => token,
        Some(token) => format!("{token} {hex}"),
        None => hex,
    })
}

// ---------------------------------------------------------------------------
// Values
// ---------------------------------------------------------------------------

/// A whole number without its `.0`; folding makes it a float again.
fn short(number: f64) -> Value {
    if number.fract() == 0.0 && number.abs() < 1e15 && !(number == 0.0 && number.is_sign_negative())
    {
        json!(number as i64)
    } else {
        json!(number)
    }
}

/// Equality that tells `-0.0` from `0.0`, which `==` does not.
pub(crate) fn identical(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(a), Value::Number(b)) => {
            a == b && a.as_f64().map(f64::to_bits) == b.as_f64().map(f64::to_bits)
        }
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| identical(a, b))
        }
        (Value::Object(a), Value::Object(b)) => {
            a.len() == b.len()
                && a.iter()
                    .all(|(key, a)| b.get(key).is_some_and(|b| identical(a, b)))
        }
        _ => left == right,
    }
}

fn has(el: &FnxElement, keys: &[&str]) -> bool {
    keys.iter().any(|key| el.attrs.contains_key(*key))
}

fn over(defaults: Value, rest: Map<String, Value>) -> Map<String, Value> {
    let mut object = match defaults {
        Value::Object(object) => object,
        _ => Map::new(),
    };
    object.extend(rest);
    object
}

fn take_object(el: &mut FnxElement, key: &str) -> Folded<Map<String, Value>> {
    match el.attrs.remove(key) {
        None | Some(Value::Null) => Ok(Map::new()),
        Some(Value::Object(object)) => Ok(object),
        Some(other) => Err(format!("`{key}` is an object, not {other}")),
    }
}

fn take_number(el: &mut FnxElement, key: &str) -> Folded<Option<f64>> {
    el.attrs
        .remove(key)
        .map(|value| {
            value
                .as_f64()
                .filter(|number| number.is_finite())
                .ok_or_else(|| format!("`{key}` is a number, `{key}={{8}}`, not {value}"))
        })
        .transpose()
}

fn take_word(el: &mut FnxElement, key: &str) -> Folded<Option<String>> {
    el.attrs
        .remove(key)
        .map(|value| match value {
            Value::String(text) => Ok(text),
            other => Err(format!("`{key}` is text, `{key}=\"…\"`, not {other}")),
        })
        .transpose()
}

fn take_flag(el: &mut FnxElement, key: &str) -> Folded<Option<bool>> {
    el.attrs
        .remove(key)
        .map(|value| {
            value
                .as_bool()
                .ok_or_else(|| format!("`{key}` is {{true}} or {{false}}, not {value}"))
        })
        .transpose()
}

/// One length for every side, `[vertical, horizontal]`, or all four from the
/// top clockwise.
fn sides(value: &Value) -> Folded<[f64; 4]> {
    let numbers: Option<Vec<f64>> = match value {
        Value::Array(items) => items.iter().map(Value::as_f64).collect(),
        value => value.as_f64().map(|all| vec![all]),
    };
    match numbers.as_deref() {
        Some([all]) => Ok([*all; 4]),
        Some([vertical, horizontal]) => Ok([*vertical, *horizontal, *vertical, *horizontal]),
        Some([top, right, bottom, left]) => Ok([*top, *right, *bottom, *left]),
        _ => Err(format!(
            "`padding` is {{16}}, {{[12, 24]}} or {{[top, right, bottom, left]}}, not {value}"
        )),
    }
}

fn css_word(word: &str) -> &str {
    word.trim_start_matches("flex-")
}

fn counter_align(key: &str, word: &str) -> Folded<String> {
    match css_word(word) {
        word @ ("start" | "center" | "end" | "stretch" | "baseline") => Ok(word.to_owned()),
        _ => Err(format!(
            "`{key}` is start, center, end, stretch or baseline, not {word:?}"
        )),
    }
}

/// `#RRGGBB`, `$Collection/Name`, or both: the token and the color to hold
/// until it resolves.
fn token_and_color(text: &str) -> Folded<(Option<String>, Value)> {
    let text = text.trim();
    if !text.starts_with('$') {
        return Ok((None, color(text)?));
    }
    match text.rsplit_once(' ') {
        Some((token, literal)) if literal.starts_with('#') && color(literal).is_ok() => {
            Ok((Some(token.trim().to_owned()), color(literal)?))
        }
        _ => Ok((Some(text.to_owned()), unresolved())),
    }
}

/// The text of a color attribute, also from `fill={fnxColor("#RRGGBB")}`.
fn color_word(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Object(color) => crate::color::color_obj_to_hex(color),
        _ => None,
    }
}

fn color(text: &str) -> Folded<Value> {
    let hex = match text {
        "white" => "#FFFFFF".to_owned(),
        "black" => "#000000".to_owned(),
        "transparent" => "#00000000".to_owned(),
        // `#FFF`, as CSS writes it.
        text if matches!(text.len(), 4 | 5) && text.starts_with('#') => {
            text.chars().skip(1).fold("#".to_owned(), |hex, digit| {
                hex + &format!("{digit}{digit}")
            })
        }
        text => text.to_owned(),
    };
    crate::color::hex_to_color(&hex).ok_or_else(|| {
        format!("a color is \"#RRGGBB\" or a \"$Collection/Name\" token, not {text:?}")
    })
}

fn bind(el: &mut FnxElement, property: &str, token: String) -> Folded {
    let bindings = el
        .attrs
        .entry("bindings".to_owned())
        .or_insert_with(|| json!({}));
    let Some(map) = bindings.as_object_mut() else {
        return Err(format!(
            "`{property}` has a token here and `bindings` is a list; write both one way"
        ));
    };
    if map.insert(property.to_owned(), json!(token)).is_some() {
        return Err(format!("`bindings` gives {property} another token"));
    }
    Ok(())
}

/// Take a binding spelled by name out of `bindings`.
fn unbind(el: &mut FnxElement, property: &str) -> Option<String> {
    let bindings = el.attrs.get_mut("bindings")?.as_object_mut()?;
    let token = bindings
        .get(property)?
        .as_str()
        .filter(|token| token.starts_with('$'))?
        .to_owned();
    bindings.remove(property);
    if bindings.is_empty() {
        el.attrs.remove("bindings");
    }
    Some(token)
}

fn address(el: &FnxElement) -> String {
    match el.attrs.get("name").and_then(Value::as_str) {
        Some(name) => format!("<{} name={name:?}>", el.tag),
        None => format!("<{}>", el.tag),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::refs::RefTable;
    use crate::{FnxSidecar, FnxSourceMirror, IdEntry, parse_doc, parse_doc_with};
    use std::sync::Arc;

    fn element(source: &str) -> FnxElement {
        parse_doc(source).unwrap_or_else(|error| panic!("{error}: {source}"))
    }

    fn tokens(emit_names: bool) -> RefTable {
        let mut table = RefTable::new(emit_names);
        for (name, id) in [
            ("Theme/surface", "01J00000000000000000000001"),
            ("Theme/line", "01J00000000000000000000002"),
            ("Type/Body", "01J00000000000000000000003"),
            ("radius/md", "01J00000000000000000000004"),
        ] {
            table.insert_variable(name, id);
        }
        table
    }

    #[test]
    fn plain_templates_match_the_document() {
        let layout = serde_json::to_value(fanta_doc::AutoLayout::default()).unwrap();
        assert_eq!(layout_defaults(), layout);
        let style = serde_json::to_value(fanta_doc::TextStyle::default()).unwrap();
        assert_eq!(text_defaults(), style);
        let stroke =
            serde_json::to_value(fanta_doc::Stroke::solid(fanta_doc::Color::BLACK, 1.0)).unwrap();
        assert_eq!(stroke_defaults(), stroke);
        let object = json!({ "grow": 1.0, "align_self": "stretch", "absolute": true });
        let child: fanta_doc::LayoutChild = serde_json::from_value(object.clone()).unwrap();
        assert_eq!(serde_json::to_value(child).unwrap(), object);
    }

    #[test]
    fn plain_attributes_say_what_their_json_says() {
        for (plain, canonical) in [
            (
                r##"<Frame layout="column" gap={16} padding={[96, 24]} background="#FFFFFF" width={390} height={844} />"##,
                r##"<Frame clip_size={[390.0, 844.0]} background={{"kind": "solid", "color": fnxColor("#FFFFFF")}} auto_layout={{"mode": "vertical", "spacing": 16.0, "padding": [96.0, 24.0, 96.0, 24.0], "child_layout": true, "counter_align": "start", "counter_sizing": "fixed", "counter_spacing": 0.0, "flow_reverse": false, "primary_align": "start", "primary_sizing": "fixed", "reverse_z": false, "wrap": false}} />"##,
            ),
            (
                r##"<Text content="Your team" font_size={24} font_weight={600} color="#111827" />"##,
                r##"<Text content="Your team" style={{"size_px": 24.0, "weight": 600, "color": fnxColor("#111827"), "font_family": "Inter", "italic": false, "letter_spacing": 0.0, "line_height": 1.2}} />"##,
            ),
            (
                r##"<Rect width={40} height={40} fill="#E5E7EB" border="1 #DDDDDD" />"##,
                r##"<Rect width={40} height={40} fills={[{"kind": "solid", "color": fnxColor("#E5E7EB")}]} strokes={[{"align": "inside", "cap": "butt", "dash": [], "join": "miter", "miter_limit": 4.0, "paint": {"kind": "solid", "color": fnxColor("#DDDDDD")}, "width": 1.0}]} />"##,
            ),
            (
                r##"<Frame background="$Theme/surface" border_bottom="1 $Theme/line" corner_radius="$radius/md 8" />"##,
                r##"<Frame background={{"kind": "solid", "color": fnxColor("#000000")}} corner_radius={8.0} bindings={{"fill_color": "$Theme/surface", "stroke_color": "$Theme/line", "corner_radius": "$radius/md"}} strokes={[{"align": "inside", "cap": "butt", "dash": [], "join": "miter", "miter_limit": 4.0, "paint": {"kind": "solid", "color": fnxColor("#000000")}, "per_side": [0.0, 0.0, 1.0, 0.0], "width": 1.0}]} />"##,
            ),
            (
                r##"<Vector fill={fnxColor("#E5E7EB")} />"##,
                r##"<Vector fills={[{"kind": "solid", "color": fnxColor("#E5E7EB")}]} />"##,
            ),
            (
                r##"<Vector fill="none" stroke="2 #fff round" />"##,
                r##"<Vector fills={[]} strokes={[{"align": "center", "cap": "round", "dash": [], "join": "round", "miter_limit": 4.0, "paint": {"kind": "solid", "color": fnxColor("#FFFFFF")}, "width": 2.0}]} />"##,
            ),
        ] {
            assert_eq!(element(plain), element(canonical), "{plain}");
        }
    }

    /// What the source leaves out is left to the project reader, which hugs.
    #[test]
    fn an_axis_without_a_length_is_not_called_fixed() {
        let sizing = |source: &str| {
            let layout = element(source).attrs["auto_layout"].clone();
            ["primary_sizing", "counter_sizing"]
                .map(|key| layout.get(key).and_then(Value::as_str).map(str::to_owned))
        };
        let fixed = Some("fixed".to_owned());
        let hug = Some("hug".to_owned());
        assert_eq!(sizing(r#"<Frame layout="row" />"#), [None, None]);
        assert_eq!(
            sizing(r#"<Frame layout="row" width={300} />"#),
            [fixed.clone(), None]
        );
        assert_eq!(
            sizing(r#"<Frame layout="column" width={300} />"#),
            [None, fixed.clone()]
        );
        assert_eq!(
            sizing(r#"<Frame layout="row" height="hug" />"#),
            [None, hug.clone()]
        );
        assert_eq!(
            sizing(r#"<Frame layout="row" width={9} height={9} hug="width" />"#),
            [hug, fixed]
        );
    }

    #[test]
    fn filling_a_parent_follows_its_direction() {
        let row = element(
            r##"<Frame layout="row"><Frame name="a" width="fill" height="fill" /><Text content="b" width="fill" /></Frame>"##,
        );
        let child = json!({ "grow": 1.0, "align_self": "stretch" });
        assert_eq!(row.children[0].attrs["layout_child"], child);
        assert_eq!(
            row.children[1].attrs["layout_child"],
            json!({ "grow": 1.0 })
        );
        assert_eq!(row.children[1].attrs["auto_resize"], "height");
        let column = element(
            r##"<Frame layout="column"><Frame name="a" width="fill" height={48} layout="row" /></Frame>"##,
        );
        assert_eq!(
            column.children[0].attrs["layout_child"],
            json!({ "align_self": "stretch" })
        );
        assert_eq!(column.children[0].attrs["clip_size"], json!([1.0, 48.0]));
    }

    #[test]
    fn a_plain_attribute_beside_json_keeps_the_rest_of_it() {
        let text = element(
            r##"<Text content="a" font_size={14} style={{"line_height_auto_percent": 100.0, "weight": 700}} />"##,
        );
        let style = &text.attrs["style"];
        assert_eq!(style["size_px"], json!(14.0));
        assert_eq!(style["weight"], json!(700));
        assert_eq!(style["line_height_auto_percent"], json!(100.0));
    }

    #[test]
    fn mistakes_name_the_element_and_the_choices() {
        for (source, expected) in [
            (r##"<Frame name="Card" gap={8} />"##, "`layout`"),
            (
                r##"<Frame name="Card" layout="rows" />"##,
                "\"row\", \"column\"",
            ),
            (
                r##"<Frame name="Card" layout="row" justify="middle" />"##,
                "between",
            ),
            (r##"<Frame name="Card" background="red" />"##, "#RRGGBB"),
            (r##"<Frame name="Card" width="fill" />"##, "parent"),
            (r##"<Text name="Card" font_size="big" />"##, "font_size"),
            (
                r##"<Frame name="Card" layout="row" padding={[1, 2, 3]} />"##,
                "padding",
            ),
        ] {
            let error = parse_doc(source).expect_err(source).to_string();
            assert!(
                error.contains(expected) && error.contains("Card"),
                "{source}: {error}"
            );
        }
    }

    fn spelled(source: &str) -> FnxElement {
        fn all(el: &mut FnxElement) {
            sugar_plain(el, |_| true);
            el.children.iter_mut().for_each(all);
        }
        let mut root = element(source);
        let canonical = root.clone();
        all(&mut root);
        let mut back = root.clone();
        desugar_plain(&mut back).expect("folds back");
        assert_eq!(back, canonical, "spelling is lossless");
        root
    }

    #[test]
    fn spelling_is_short_and_only_where_it_is_lossless() {
        let row = spelled(
            r##"<Frame clip_size={[58.0, 32.0]} auto_layout={{"child_layout": true, "counter_align": "center", "counter_sizing": "fixed", "counter_spacing": 0.0, "flow_reverse": false, "mode": "horizontal", "padding": [6.0, 10.0, 7.0, 10.0], "primary_align": "space_between", "primary_sizing": "hug", "reverse_z": false, "spacing": 8.0, "wrap": false}} />"##,
        );
        assert_eq!(
            row.attrs
                .iter()
                .map(|(key, value)| format!("{key}={value}"))
                .collect::<Vec<_>>(),
            [
                r#"align="center""#,
                "clip_size=[58.0,32.0]",
                "gap=8",
                r#"hug="width""#,
                r#"justify="between""#,
                r#"layout="row""#,
                "padding=[6,10,7,10]",
            ]
        );
        // A field no plain attribute has stays in the JSON, alone.
        let text = spelled(
            r##"<Text style={{"color": fnxColor("#EBEBEB"), "font_family": "Source Sans Pro", "italic": false, "letter_spacing": 0.0, "line_height": 1.2, "line_height_auto_percent": 100.0, "size_px": 14.5, "weight": 400}} />"##,
        );
        assert_eq!(text.attrs["font_size"], json!(14.5));
        assert_eq!(
            text.attrs["style"],
            json!({ "line_height_auto_percent": 100.0 })
        );
        // Integers where the document writes floats, a missing default, a
        // gradient and two fills have no exact plain spelling.
        for source in [
            r##"<Frame clip_size={[1.0, 1.0]} auto_layout={{"mode": "horizontal", "spacing": 12}} />"##,
            r##"<Text style={{"size_px": 16.0}} />"##,
            r##"<Frame background={{"kind": "gradient", "gradient": {}}} />"##,
            r##"<Vector fills={[{"kind": "solid", "color": fnxColor("#FFFFFF")}, {"kind": "solid", "color": fnxColor("#000000")}]} />"##,
        ] {
            assert_eq!(spelled(source), element(source), "{source}");
        }
    }

    #[test]
    fn a_shape_prints_under_its_shorthand_with_plain_paint() {
        let table = tokens(true);
        let source = r##"<Rect width={40} height={40} corner_radius="$radius/md 8" fill="$Theme/surface #E5E7EB" stroke="2 #111827" />"##;
        let root = parse_doc_with(source, &table).expect("parse");
        assert_eq!(root.tag, "Vector");
        let text = crate::print_doc_with("P", &root, &table);
        for spelling in [
            "<Rect ",
            r##"corner_radius="$radius/md 8""##,
            r##"fill="$Theme/surface #E5E7EB""##,
            r##"stroke="2 #111827""##,
        ] {
            assert!(text.contains(spelling), "{spelling}: {text}");
        }
        assert_eq!(
            parse_doc_with(&text, &table).expect("reparse"),
            root,
            "{text}"
        );
    }

    /// `==` calls the two zeros equal, so a default of `0.0` would swallow it.
    #[test]
    fn a_negative_zero_is_not_dropped_as_a_default() {
        let source = r##"<Frame auto_layout={{"mode": "horizontal", "spacing": -0.0}} />"##;
        let root = element(source);
        let text = crate::print_doc("P", &root);
        let stored = parse_doc_with(&text, &RefTable::default()).expect("reparse");
        let spacing = stored.attrs["auto_layout"]["spacing"]
            .as_f64()
            .expect("a gap");
        assert!(spacing == 0.0 && spacing.is_sign_negative(), "{text}");
    }

    #[test]
    fn every_sample_design_spells_losslessly() {
        fn files(folder: &std::path::Path, found: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(folder).expect("folder").flatten() {
                let path = entry.path();
                if path.is_dir() {
                    files(&path, found);
                } else if path.extension().is_some_and(|extension| extension == "fnx") {
                    found.push(path);
                }
            }
        }
        let mut found = Vec::new();
        let samples = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/samples");
        files(&samples, &mut found);
        assert!(found.len() > 20);
        for file in found {
            spelled(&std::fs::read_to_string(&file).expect("sample"));
        }
    }

    fn mirror(source: &str, table: &Arc<RefTable>) -> (FnxSourceMirror, FnxElement) {
        let sidecar = FnxSidecar {
            root_parent: None,
            ids: vec![IdEntry {
                id: "ROOT0000000000000000000000".into(),
                index: json!(1.0),
                tag: Some("Frame".into()),
                name: Some("Card".into()),
                parent_index: None,
            }],
        };
        (
            FnxSourceMirror::from_source_with(source, &sidecar, Arc::clone(table)).expect("mirror"),
            parse_doc_with(source, table).expect("parse"),
        )
    }

    fn set_layout(el: &mut FnxElement, key: &str, value: Value) {
        el.attrs.get_mut("auto_layout").expect("a layout")[key] = value;
    }

    /// A canvas edit changes the one attribute it is about, in the author's
    /// spelling.
    #[test]
    fn a_canvas_edit_keeps_the_authors_plain_attributes() {
        let table = Arc::new(tokens(true));
        let source = r##"<Frame name="Card" layout="row" gap={8} padding={16} background="$Theme/surface" width={300} height={80} />"##;
        let (mut mirror, before) = mirror(source, &table);
        let mut edit = |change: &dyn Fn(&mut FnxElement), from: &FnxElement| {
            let mut after = from.clone();
            change(&mut after);
            mirror
                .patch_element_delta("ROOT0000000000000000000000", from, &after)
                .expect("patch");
            let text = mirror.render();
            assert_eq!(
                parse_doc_with(&text, &table).expect("reparse"),
                after,
                "{text}"
            );
            (after, text)
        };
        let (wider, text) = edit(&|el| set_layout(el, "spacing", json!(12.0)), &before);
        assert_eq!(text, source.replace("gap={8}", "gap={12}"));
        let (resized, text) = edit(
            &|el| {
                el.attrs.insert("clip_size".into(), json!([320.0, 80.0]));
            },
            &wider,
        );
        assert!(
            text.contains("width={320.0}") && text.contains("layout=\"row\""),
            "{text}"
        );
        let (rebound, text) = edit(
            &|el| {
                el.attrs.insert(
                    "bindings".into(),
                    json!([[{ "prop": "fill_color", "index": 0 }, "01J00000000000000000000002"]]),
                );
            },
            &resized,
        );
        assert!(text.contains(r#"background="$Theme/line""#), "{text}");
        // No plain attribute says this, so the JSON says it beside the rest.
        let (_, text) = edit(&|el| set_layout(el, "reverse_z", json!(true)), &rebound);
        assert!(
            text.contains(r#"gap={12}"#) && text.contains(r#"auto_layout={{"reverse_z": true}}"#),
            "{text}"
        );
    }

    #[test]
    fn tokens_in_plain_attributes_are_references() {
        let table = tokens(false);
        let source =
            r##"<Frame name="Card" background="$Theme/surface" border="1 $Theme/line #DDDDDD" />"##;
        let sidecar = FnxSidecar {
            root_parent: None,
            ids: vec![IdEntry {
                id: "ROOT0000000000000000000000".into(),
                index: json!(1.0),
                tag: Some("Frame".into()),
                name: Some("Card".into()),
                parent_index: None,
            }],
        };
        let found =
            crate::source_reference_nodes_with(source, &sidecar, &table).expect("references");
        assert_eq!(
            found[0].1.attrs["bindings"],
            json!([
                [{ "prop": "fill_color", "index": 0 }, "01J00000000000000000000001"],
                [{ "prop": "stroke_color", "index": 0 }, "01J00000000000000000000002"],
            ])
        );
        let parsed = parse_doc_with(source, &table).expect("parse");
        assert_eq!(parsed.attrs["strokes"][0]["paint"]["color"]["r"], 0xDD);
    }
}
