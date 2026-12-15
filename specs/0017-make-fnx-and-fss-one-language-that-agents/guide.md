<!-- Draft of the agent guide of R18. Once T1 lands it is generated from the schema. A project adds its own components and tokens below it. -->

# FNX in one page

FNX describes user interfaces. `name.fnx` holds structure, `name.fss` holds style. Nothing is executed: no JavaScript, no expressions. Attribute values are `"text"` or `{json}`.

## Structure (.fnx)
- A file has imports, then ONE root: `<Component name="X">`, `<Page name="X" route="/x">` or `<Stories component="X">`.
- Elements: `Frame` (a box), `Text` (`content`), `Image` (`src`, `alt`), `Input` (a field the user fills, drawn with its `label`: `type`, `value`, `placeholder`, `disabled`; types: text, email, password, number, search, date, multiline, checkbox, and select or radio with `options={["viewer", "editor"]}`), `Slot` (where the caller's children go).
- Every element has a `name`, unique in the file, kebab-case. It is how style, tests and tools address it.
- Components and pages take props. `<Prop name="label" type="text" default="Save" />`. Types: text, number, bool, color, image, list. A choice: `<Prop name="tone" values={["primary", "danger"]} default="primary" />`. A list: `<Prop name="rows" type="list" default={[{"title": "A"}]} />`.
- Read a prop with `$`: `content="$label"`. Repeat an element with `each="$rows"`; inside it read `$item.title`. Show an element only when a prop is set (not empty, not false) with `when="$error"`, or only when it is not with `unless="$rows"`. A `$` before a digit is plain text: `"$29"`.
- `<Event name="save" />` declares what a component reports. `on_press="save"` raises it. `to="/route"` navigates, on any element or component. An element with `role="form"` raises `on_submit`, which carries the value of every `Input` inside it by name; `on_press="submit"` on a button inside sends it.
- Use a component by its name: `<Button name="send" label="Send" tone="danger" on_press="save" />`. Use an existing component before drawing your own. Import it first: `import { Button } from "../button/button.fnx";`
- Meaning: `role` (button, link, heading, textbox, list, listitem, navigation, form, alert, img, tab, table, row, columnheader, cell), `label` (accessible name, only when no text inside says it), `level={1}` (headings).

## Style (.fss), imported with `import "./name.fss";`
- A rule selects an element by its name: `.title { ... }`. Add a state: `.root:hover` (hover, pressed, focus, disabled). Add a prop value: `.root[tone=danger]`, `.root[open=true]`. Group with commas.
- Properties: `layout` (row, column, grid, free), `gap`, `padding`, `align`, `justify`, `wrap`, `width`, `height`, `min-width`, `max-width` (number, `fill` for an equal share of the free space, `hug`), `background`, `color`, `border`, `border-radius`, `shadow`, `opacity`, `typography`, `text-align`, `columns`, `transition`.
- Numbers have no unit. `padding: 12 24;` `border: 1 $color/line;` `columns: 4;` or `columns: 2fr 1fr 120;`
- Colors, radii, type and shadows come from tokens: `$color/action`. Never write a literal color.

## Example
```tsx
import "./button.fss";

<Component name="Button" role="button" label="$label">
  <Prop name="label" type="text" default="Continue" />
  <Prop name="tone" values={["primary", "danger"]} default="primary" />
  <Event name="press" />

  <Frame name="root" on_press="press">
    <Text name="text" content="$label" />
  </Frame>
</Component>
```
```css
.root { layout: row; padding: 12 24; border-radius: $radius/md; background: $color/action; }
.root:hover { background: $color/action-hover; }
.root[tone=danger] { background: $color/danger; }
.text { typography: $type/button; color: $color/on-action; }
```
Stories:
```tsx
import { Button } from "./button.fnx";

<Stories component="Button">
  <Story name="Danger"><Button name="cta" label="Delete" tone="danger" /></Story>
  <Story name="Keyboard">
    <Button name="cta" />
    <Step press="Tab" />
    <Expect on="cta" state="focus" />
  </Story>
</Stories>
```
