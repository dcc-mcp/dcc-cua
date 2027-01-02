# Changelog

## [0.11.0](https://github.com/dcc-mcp/dcc-cua/compare/dcc-cua-browser-extension-v0.10.1...dcc-cua-browser-extension-v0.11.0) (2027-01-02)


### Features

* **extension,windows,sdk:** upgrade shadow DOM diffing, select controls, peer auth, and native click/UIA reliability ([#751](https://github.com/dcc-mcp/dcc-cua/issues/751)) ([94d7c29](https://github.com/dcc-mcp/dcc-cua/commit/94d7c29e2401ddfb74992adc0d8b418c42cb7645))

## [0.10.1](https://github.com/dcc-mcp/dcc-cua/compare/dcc-cua-browser-extension-v0.10.0...dcc-cua-browser-extension-v0.10.1) (2026-12-29)


### Bug Fixes

* preserve launch diagnostics and recovery on latest main ([a609df0](https://github.com/dcc-mcp/dcc-cua/commit/a609df053efe3488eab314d656845cf27f3243aa))
* scope CI checks and verify assets before release ([#662](https://github.com/dcc-mcp/dcc-cua/issues/662)) ([f4ead67](https://github.com/dcc-mcp/dcc-cua/commit/f4ead67f6fa07b4262e79c785dc7072a9cd2278b))

## [0.10.0](https://github.com/dcc-mcp/dcc-cua/compare/dcc-cua-browser-extension-v0.9.0...dcc-cua-browser-extension-v0.10.0) (2026-12-21)


### Features

* **browser-extension:** track and safely close task-created tabs ([d6ed728](https://github.com/dcc-mcp/dcc-cua/commit/d6ed7287da7eaebe9301bca2bef8af95b923634e))
* **browser-extension:** track and safely close task-created tabs ([64e6a20](https://github.com/dcc-mcp/dcc-cua/commit/64e6a20cfdca000d90ceaea0c73da25d5d8be8b2))


### Bug Fixes

* **browser-extension:** enforce tab cleanup authorization and pairing isolation ([b25969f](https://github.com/dcc-mcp/dcc-cua/commit/b25969ff5d6ab5cfcc2aa2adfc073681c42780c5))

## [0.9.0](https://github.com/dcc-mcp/dcc-cua/compare/dcc-cua-browser-extension-v0.8.0...dcc-cua-browser-extension-v0.9.0) (2026-12-17)


### Features

* batch verified window actions and coordinate shared input ([#596](https://github.com/dcc-mcp/dcc-cua/issues/596)) ([33df1f7](https://github.com/dcc-mcp/dcc-cua/commit/33df1f76e2e4c9a6bd8bd19979ce6715973504bc))
* **browser-extension:** add container-scoped light-DOM mode, resize re-projection, and multi-DPI scaling ([#591](https://github.com/dcc-mcp/dcc-cua/issues/591)) ([ff4b2c1](https://github.com/dcc-mcp/dcc-cua/commit/ff4b2c1f95166e41d2a60934c98896c318b48038))

## [0.8.0](https://github.com/dcc-mcp/dcc-cua/compare/dcc-cua-browser-extension-v0.7.0...dcc-cua-browser-extension-v0.8.0) (2026-12-13)


### Features

* **browser,host:** add optional tabs-permission list_open_tabs, claim_tab, and activate_tab ([ed4bf37](https://github.com/dcc-mcp/dcc-cua/commit/ed4bf37126dba4d8b6b4608d3813a85de8d3c1ec))
* **extension:** add opt-in CDP enhanced mode and same-origin lease while keeping minimal MV3 defaults ([fff2c80](https://github.com/dcc-mcp/dcc-cua/commit/fff2c80114cc87209936a131bb364e4eec59df56))


### Bug Fixes

* **browser,host:** address CodeRabbit review feedback for open-tab control ([73cfb6a](https://github.com/dcc-mcp/dcc-cua/commit/73cfb6a486aa260d30d52a6c976118308e831b78))
* **overlay,fence,config:** address CodeRabbit review findings ([e70dcbf](https://github.com/dcc-mcp/dcc-cua/commit/e70dcbf86c4fa752ecbe157622db3ed04e07d462))


### Performance Improvements

* **overlay,fence:** add adaptive FPS tiering, time-true spring motion, and RDP cadence backoff ([47b3e11](https://github.com/dcc-mcp/dcc-cua/commit/47b3e11118c3cdaf67044f3fbbc4d45b19f5199c))

## [0.7.0](https://github.com/dcc-mcp/dcc-cua/compare/dcc-cua-browser-extension-v0.6.0...dcc-cua-browser-extension-v0.7.0) (2026-12-12)


### Features

* align companion artwork and browser icons ([dc320f2](https://github.com/dcc-mcp/dcc-cua/commit/dc320f2e0b69c3aae00d362283cb3f84c937460f))

## [0.6.0](https://github.com/dcc-mcp/dcc-cua/compare/dcc-cua-browser-extension-v0.5.1...dcc-cua-browser-extension-v0.6.0) (2026-12-10)


### Features

* wire browser tab group lookup into task routes ([ebc3fcb](https://github.com/dcc-mcp/dcc-cua/commit/ebc3fcb04213dedfd797279bd76d9b6d4a1c81d8))

## [0.5.1](https://github.com/dcc-mcp/dcc-cua/compare/dcc-cua-browser-extension-v0.5.0...dcc-cua-browser-extension-v0.5.1) (2026-12-08)


### Bug Fixes

* **extension,cli:** harden paired form automation, deferred reload, and store preflight pin ([#534](https://github.com/dcc-mcp/dcc-cua/issues/534)) ([c8431aa](https://github.com/dcc-mcp/dcc-cua/commit/c8431aa80957939614304a3c2fb5f40b251b34d1))

## [0.5.0](https://github.com/dcc-mcp/dcc-cua/compare/dcc-cua-browser-extension-v0.4.2...dcc-cua-browser-extension-v0.5.0) (2026-12-08)


### Features

* **browser-extension:** align Fold Dango UX, restrained Dynamic Island, Human-in-the-Loop & Policy Panel ([#508](https://github.com/dcc-mcp/dcc-cua/issues/508)) ([9b6101e](https://github.com/dcc-mcp/dcc-cua/commit/9b6101eeb20bd9f02d93f7e017ea21da70d20231))
* **browser:** cross-platform semantic tab groups and design doc ([#512](https://github.com/dcc-mcp/dcc-cua/issues/512)) ([#514](https://github.com/dcc-mcp/dcc-cua/issues/514)) ([4c29255](https://github.com/dcc-mcp/dcc-cua/commit/4c29255be45d71546036a41f32343e996da94d8a))
* **companion:** unify default Swarm Companion, DCC/creative VFX, soft-body dynamics, and data-driven FX extensibility ([#486](https://github.com/dcc-mcp/dcc-cua/issues/486)) ([7b5297e](https://github.com/dcc-mcp/dcc-cua/commit/7b5297ef2fc8908ea062a77bda11065938a06321))
* **cua:** optimize browser extension, add CDP provider, Qt/UE in-process probes, and Windows pipe client ([bccfc8b](https://github.com/dcc-mcp/dcc-cua/commit/bccfc8bdb342b8470d0478c17cbfa4cb855d21d3))
* **cua:** upgrade CVSDK, Swarm Cursors companion architecture, and automated browser extension ([33b9105](https://github.com/dcc-mcp/dcc-cua/commit/33b910582c75a9555f1b84d7cc86a65cdc33bf25))
* **indicator,browser:** refine swarm companion studio styling and de-clutter VFX ([#488](https://github.com/dcc-mcp/dcc-cua/issues/488)) ([8c86206](https://github.com/dcc-mcp/dcc-cua/commit/8c86206db8b6a123bccb99ba39c3f2f15048e817))
* **release:** package and self-update dcc-cua-uia.exe in Windows SKU ([#479](https://github.com/dcc-mcp/dcc-cua/issues/479)) ([eabf8bc](https://github.com/dcc-mcp/dcc-cua/commit/eabf8bc78760d7e089ad2323c921cdd21673d726))
* **release:** package C ABI SDK shared library and header in cross-platform SKUs ([#485](https://github.com/dcc-mcp/dcc-cua/issues/485)) ([0a98178](https://github.com/dcc-mcp/dcc-cua/commit/0a9817863173691039ac5396930089e22d5819ac))


### Bug Fixes

* budget cold Intel native release builds ([#527](https://github.com/dcc-mcp/dcc-cua/issues/527)) ([9d26136](https://github.com/dcc-mcp/dcc-cua/commit/9d261365b5fd93ad71146db8a32b192ecda6ec51))
* gate releases on exact-source CI ([a4944c5](https://github.com/dcc-mcp/dcc-cua/commit/a4944c570384bc29fbfa41b58f9dc4cf3187379f))
* publish extension updater checksums ([#528](https://github.com/dcc-mcp/dcc-cua/issues/528)) ([aefb109](https://github.com/dcc-mcp/dcc-cua/commit/aefb109d8eae2fd2316935c1bd7d05b4524f503b))
* use reviewed macOS toolchain in release builds ([#475](https://github.com/dcc-mcp/dcc-cua/issues/475)) ([82caf55](https://github.com/dcc-mcp/dcc-cua/commit/82caf551ec79b0f382caea539811a9988f34f279))

## [0.4.2](https://github.com/dcc-mcp/dcc-cua/compare/dcc-cua-browser-extension-v0.4.1...dcc-cua-browser-extension-v0.4.2) (2026-11-23)


### Bug Fixes

* **ci:** preserve signal failures in Intel diagnostics ([90c4878](https://github.com/dcc-mcp/dcc-cua/commit/90c4878ee4124feffca15da94985f42032a9506d))

## [0.4.1](https://github.com/dcc-mcp/dcc-cua/compare/dcc-cua-browser-extension-v0.4.0...dcc-cua-browser-extension-v0.4.1) (2026-11-13)


### Bug Fixes

* **extension:** distinguish native handshake from task readiness ([#382](https://github.com/dcc-mcp/dcc-cua/issues/382)) ([58acc8e](https://github.com/dcc-mcp/dcc-cua/commit/58acc8ea474e3454084b54bfa96941db4780e0bf))
* integrate verified artifact reader into window discovery CI ([e6ceb5e](https://github.com/dcc-mcp/dcc-cua/commit/e6ceb5ea6fccfaad3e98e8bcbfb64f9d8f9d11db))
* merge current main into window discovery candidate ([de00ca1](https://github.com/dcc-mcp/dcc-cua/commit/de00ca12184bb5798064e8249c52c5cb75583330))

## [0.4.0](https://github.com/dcc-mcp/dcc-cua/compare/dcc-cua-browser-extension-v0.3.2...dcc-cua-browser-extension-v0.4.0) (2026-10-27)


### Features

* **extension:** add scoped same-origin tab navigation ([c106421](https://github.com/dcc-mcp/dcc-cua/commit/c1064212bb6b726ae9836837712b4345393edd24))


### Bug Fixes

* **extension:** retain providers after navigation preflight refusals ([b71aef0](https://github.com/dcc-mcp/dcc-cua/commit/b71aef0083aba08f2ab076453fc28991eaac42dd))

## [0.3.2](https://github.com/dcc-mcp/dcc-cua/compare/dcc-cua-browser-extension-v0.3.1...dcc-cua-browser-extension-v0.3.2) (2026-10-22)


### Bug Fixes

* bind extension pairing and input to authorized tasks ([ace0600](https://github.com/dcc-mcp/dcc-cua/commit/ace0600117840a2a31bb81e5050866eff77f6043))
* clear rejected native browser pairings ([1d31a5e](https://github.com/dcc-mcp/dcc-cua/commit/1d31a5e365d7d8cf7a3ca14f9f51ad94e1ba645b))
* **extension:** bind browser input to authorized tasks ([#365](https://github.com/dcc-mcp/dcc-cua/issues/365)) ([ef46bf3](https://github.com/dcc-mcp/dcc-cua/commit/ef46bf3fe66570b0012b2c211f968eb6ccd3d84a))
* integrate provider startup and disconnect cleanup ([6b95e3d](https://github.com/dcc-mcp/dcc-cua/commit/6b95e3ddb861be087cf7fb9368e452d7cb8106ed))
* integrate provider startup and disconnect cleanup ([0aa44d2](https://github.com/dcc-mcp/dcc-cua/commit/0aa44d2dd436229dd014bb80f89d3312abcdc9c4))
* reconcile Driver SDK upgrade with main ([d5242f5](https://github.com/dcc-mcp/dcc-cua/commit/d5242f5b13f8db1820387512e8acbe819f8acfef))

## [0.3.1](https://github.com/dcc-mcp/dcc-cua/compare/dcc-cua-browser-extension-v0.3.0...dcc-cua-browser-extension-v0.3.1) (2026-10-19)


### Bug Fixes

* **release:** bind draft sources before read-only builds ([b0038fc](https://github.com/dcc-mcp/dcc-cua/commit/b0038fc1d1be182e6a0f6dd7a596d9cb844cddce))

## [0.3.0](https://github.com/dcc-mcp/dcc-cua/compare/dcc-cua-browser-extension-v0.2.4...dcc-cua-browser-extension-v0.3.0) (2026-10-17)


### Features

* integrate exact-window capture and single executable delivery ([#330](https://github.com/dcc-mcp/dcc-cua/issues/330)) ([7a3bc05](https://github.com/dcc-mcp/dcc-cua/commit/7a3bc05d135f90ecd892924b941a6525aadbddc9))

## [0.2.4](https://github.com/dcc-mcp/dcc-cua/compare/dcc-cua-browser-extension-v0.2.3...dcc-cua-browser-extension-v0.2.4) (2026-10-16)


### Bug Fixes

* **ci:** use public npm tarballs for browser extension ([8c5782e](https://github.com/dcc-mcp/dcc-cua/commit/8c5782e29be7f8254f63aef7ac7748bc9afc9b1b))

## [0.2.3](https://github.com/dcc-mcp/dcc-cua/compare/dcc-cua-browser-extension-v0.2.2...dcc-cua-browser-extension-v0.2.3) (2026-10-13)


### Bug Fixes

* **cli:** add console-free MCP entry point ([#316](https://github.com/dcc-mcp/dcc-cua/issues/316)) ([4bde8f0](https://github.com/dcc-mcp/dcc-cua/commit/4bde8f072ba94c9ec7cf5f33d5bd3e81aab9c0a7))

## [0.2.2](https://github.com/dcc-mcp/dcc-cua/compare/dcc-cua-browser-extension-v0.2.1...dcc-cua-browser-extension-v0.2.2) (2026-09-13)


### Bug Fixes

* **cli:** enforce structured stream boundaries ([af8a5d6](https://github.com/dcc-mcp/dcc-cua/commit/af8a5d66858a4281b22ed1a51137edb1c24c79cb))
* contain private worker diagnostics ([b6d6681](https://github.com/dcc-mcp/dcc-cua/commit/b6d668199a3c3b0480c614c0be699c777c7aff78))
* harden CI artifact identity gates ([988e191](https://github.com/dcc-mcp/dcc-cua/commit/988e1918cc863332880298efe4769b4a52148e0a))
* remove redundant task authorization gate ([#261](https://github.com/dcc-mcp/dcc-cua/issues/261)) ([013ac8b](https://github.com/dcc-mcp/dcc-cua/commit/013ac8b18546631cb0c44032148aa0f421ab5c28))
* validate browser extension store artwork ([d7cabae](https://github.com/dcc-mcp/dcc-cua/commit/d7cabae88589b22220e4d90f829652fc35fbb11e))


### Performance Improvements

* bound browser semantic snapshot layout work ([#272](https://github.com/dcc-mcp/dcc-cua/issues/272)) ([20ccb39](https://github.com/dcc-mcp/dcc-cua/commit/20ccb399ad1f7c3ee8a76a42fe5ea4f419f1b948))
* cache browser bridge injection per document ([#271](https://github.com/dcc-mcp/dcc-cua/issues/271)) ([71c8052](https://github.com/dcc-mcp/dcc-cua/commit/71c805280fbb20e8eb3375b0ddaff8da18f1f7b8))
* cache browser pairing state ([#273](https://github.com/dcc-mcp/dcc-cua/issues/273)) ([c6263cd](https://github.com/dcc-mcp/dcc-cua/commit/c6263cd9eeddb662e3d3931917c4ba3a51acb854))

## [0.2.1](https://github.com/dcc-mcp/dcc-cua/compare/dcc-cua-browser-extension-v0.2.0...dcc-cua-browser-extension-v0.2.1) (2026-08-26)


### Bug Fixes

* grant release dispatch permission ([a53cb95](https://github.com/dcc-mcp/dcc-cua/commit/a53cb95dd4af307e3015de6345ee86bceeae48a6))
* harden release refresh contracts ([63b7ec8](https://github.com/dcc-mcp/dcc-cua/commit/63b7ec802f8c90f3f06074e3f2726bdedad039de))
* reject unsafe release archive paths ([012b616](https://github.com/dcc-mcp/dcc-cua/commit/012b616434f90f0c7be13c41a512e13a520019c7))
* validate extension assets before publish ([e302d69](https://github.com/dcc-mcp/dcc-cua/commit/e302d69267c53218686a19ccdab1a201339fa3a7))
* verify immutable release transport ([ebc5d40](https://github.com/dcc-mcp/dcc-cua/commit/ebc5d40539a512d2d9f82767b3b82202698dd66b))

## [0.2.0](https://github.com/dcc-mcp/dcc-cua/compare/dcc-cua-browser-extension-v0.1.0...dcc-cua-browser-extension-v0.2.0) (2026-08-24)


### Features

* add browser store credential preflight ([8fc6f9e](https://github.com/dcc-mcp/dcc-cua/commit/8fc6f9ed90dc98653990ee96dbd2832bf19e0492))
* automate browser store publishing ([9c777e3](https://github.com/dcc-mcp/dcc-cua/commit/9c777e32540d8bdb47ac012f12776183de911b8c))
* keep credentials outside host ipc ([84b6144](https://github.com/dcc-mcp/dcc-cua/commit/84b6144691e33f88bacc1c3ec27d4cacbd66726a))


### Bug Fixes

* align browser extension protocol contracts ([5b02594](https://github.com/dcc-mcp/dcc-cua/commit/5b02594ca1292ee795dca8837db9cdd43afe89b5))
* align safety lifecycle contracts ([#154](https://github.com/dcc-mcp/dcc-cua/issues/154)) ([a112433](https://github.com/dcc-mcp/dcc-cua/commit/a1124332bc186216b35190b7c1657553f197ffb4))
* unpin browser extension releases ([22f0833](https://github.com/dcc-mcp/dcc-cua/commit/22f083367bff3fcc4ad8d09f72d0cf28d5bf2224))

## 0.1.0 (2026-08-21)


### Features

* **browser-extension:** add WXT multi-browser provider ([576e9a5](https://github.com/dcc-mcp/dcc-cua/commit/576e9a54b47cd2aa62b44dce4fafb35284c4c838))

## Changelog

All notable changes to the DCC-CUA browser extension are documented here.

This component is versioned and released independently from the native
`dcc-cua` binary.
