# Design system

The sample that spec 0017's code generation is proven on: a Theme collection
with Light and Dark modes (seven colours, two corner radii, a spacing step and
three text styles), atoms (a Button set of Variant by State, an Input set and
a Badge), a molecule (FormField), an organism (LoginCard), and two screens,
Login and Welcome, whose buttons navigate to each other. Welcome has a short
fade-in clip.

`script/prove-design-flow` generates the React code and the engine goldens
from it, then builds Storybook and runs the generated package's golden,
accessibility and flow tests.

The files are written by `crates/fanta-site/examples/design_system_sample.rs`.
Change the example rather than the files, and rewrite them with:

```sh
cargo run --locked -p fanta-site --example design_system_sample -- docs/samples/design-system
```

To generate the code by hand into an empty folder:

```sh
cargo run --locked -p fanta-site --bin fanta-codegen -- docs/samples/design-system <folder> --offline
```
