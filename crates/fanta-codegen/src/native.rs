//! The React Native target (spec 0019 T4): the components and screens that
//! [`react::emit_package`] writes for both targets, here as React Native
//! elements that NativeWind styles, plus an Expo Router route per screen and
//! the theme's variables as NativeWind's `global.css`.

use std::collections::BTreeMap;

use fanta_doc::Doc;

use crate::ir::CodeModule;
use crate::theme::Theme;
use crate::{Finding, Target, react};

pub(crate) fn emit(
    module: &CodeModule,
    doc: &Doc,
    theme: &Theme,
    files: &mut BTreeMap<String, Vec<u8>>,
    findings: &mut Vec<Finding>,
) {
    react::emit_package(Target::Native, module, theme, files, findings);
    for screen in &module.screens {
        let route = screen.route.trim_start_matches('/');
        let file = if route.is_empty() { "index" } else { route };
        let name = &screen.name;
        files.insert(
            format!("native/app/{file}.tsx"),
            format!(
                "import {{ {name} }} from \"../src/screens/{name}/{name}\";\n\nexport default {name};\n"
            )
            .into_bytes(),
        );
    }
    // NativeWind reads the variables and mode classes from its input
    // stylesheet. The font faces stay in the theme's tokens.css: Metro does
    // not load the files a CSS url() names.
    files.insert(
        "native/global.css".to_owned(),
        format!(
            "@tailwind base;\n@tailwind components;\n@tailwind utilities;\n\n{}",
            theme.tokens_css(doc, &[], findings, Target::Native)
        )
        .into_bytes(),
    );
}
