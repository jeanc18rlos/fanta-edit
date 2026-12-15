# Tasks: Generate verified React and React Native components

One task per pull request, in order. Each task says what it changes, which
requirements it serves and how it is verified. Tick it and link the pull
request when it merges.

- [ ] **T1.** `fanta-codegen` crate: IR, theme, React emitter, stories,
  manifest and design-time accessibility findings; layer map and crate map
  (R2 to R9, R11, R13). Verify: expected-output tests on code-built
  fixtures, determinism, `script/architecture verify`.
- [ ] **T2.** `fanta-codegen` CLI in `fanta-site`: headless open, engine
  goldens, fonts, safe rewrites and the change report (R1, R10, R12).
  Verify: A1, A8 as `fanta-site` tests.
- [ ] **T3.** The package harness and the proof: Storybook, golden,
  accessibility and flow tests, the Chromatic workflow, the sample design
  system, `script/prove-design-flow` and the `web` job in Check (R14, R15,
  R17, R20). Verify: A2 to A6, A11.
- [ ] **T4.** React Native target: NativeWind emitter, Expo app, Storybook on
  react-native-web and its tests (R16, and R14 and R15 for native). Verify:
  A7 and the native half of A4.
- [ ] **T5.** The app: Export Code into `exports/code/`, the terminal panel
  and "Open in Terminal" (R18, R19). Verify: A10, `script/check-ui-feedback`,
  the Mac App Store build check.
- [ ] **T6.** Docs: the code export guide, the README flow, capabilities and
  the disabled-services binnacle for the terminal. Verify: `script/gate`.
