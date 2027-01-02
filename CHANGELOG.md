# Changelog

## [1.39.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.38.0...v1.39.0) (2027-01-02)


### Features

* **extension,windows,sdk:** upgrade shadow DOM diffing, select controls, peer auth, and native click/UIA reliability ([#751](https://github.com/dcc-mcp/dcc-cua/issues/751)) ([94d7c29](https://github.com/dcc-mcp/dcc-cua/commit/94d7c29e2401ddfb74992adc0d8b418c42cb7645))
* **sdk,windows:** add cross-platform desktop control APIs in dcc-cua-sdk ([#756](https://github.com/dcc-mcp/dcc-cua/issues/756)) ([3c375ac](https://github.com/dcc-mcp/dcc-cua/commit/3c375acb6e3e93ba7da8115f9864b777c9dd1835))


### Bug Fixes

* **ci:** retry pre-input macOS AX focus race in Blender workflow ([#746](https://github.com/dcc-mcp/dcc-cua/issues/746)) ([70a4213](https://github.com/dcc-mcp/dcc-cua/commit/70a421347b0326f74ad652c52c798c5878f77b6f))
* **macos:** recover transient AX focus read timeout before input ([#749](https://github.com/dcc-mcp/dcc-cua/issues/749)) ([e965c67](https://github.com/dcc-mcp/dcc-cua/commit/e965c679ad7092c536efc7b17b3cac10f6614e47))
* **timing:** make diagnostic phases consistent across execute_action paths ([#750](https://github.com/dcc-mcp/dcc-cua/issues/750)) ([39791b6](https://github.com/dcc-mcp/dcc-cua/commit/39791b665302e72fae26b82cdba012a8e55e93f1))


### Performance Improvements

* **host:** account for post-action response projection in click timing ([#747](https://github.com/dcc-mcp/dcc-cua/issues/747)) ([0af0f9c](https://github.com/dcc-mcp/dcc-cua/commit/0af0f9c88541c8044f4e4c93dda3b8fba118f9ac))

## [1.38.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.37.1...v1.38.0) (2027-01-01)


### Features

* **cursor:** pin and dynamically validate shared Buddy cursor contract ([d64f835](https://github.com/dcc-mcp/dcc-cua/commit/d64f8354b8e078d38a2130bf40d7e42e027430e8))
* **cursor:** pin and validate shared Buddy cursor contract ([e02af47](https://github.com/dcc-mcp/dcc-cua/commit/e02af4759750049111136a5ef09541651a9da2d7))
* pause CUA on human pointer takeover ([#723](https://github.com/dcc-mcp/dcc-cua/issues/723)) ([eced690](https://github.com/dcc-mcp/dcc-cua/commit/eced6906a23ead7e27a62b8bcfee8c57fe9a5646))
* **perception:** add opt-in scoped observation and event primitives ([#720](https://github.com/dcc-mcp/dcc-cua/issues/720)) ([5be6d79](https://github.com/dcc-mcp/dcc-cua/commit/5be6d79c2445cb299aecbcf87994fefd4c682b97))
* **sdk,windows:** add in-process NativeSession DLL API, smooth Hermite trajectories, and multi-language SDK bindings ([07d56ed](https://github.com/dcc-mcp/dcc-cua/commit/07d56edfabf45f4a35ebeab4f2ef1fccad03224e))
* **sdk,windows:** in-process NativeSession DLL API, smooth trajectories, and Python/C++/Node.js bindings ([7c52b16](https://github.com/dcc-mcp/dcc-cua/commit/7c52b16f705651b270deff06c72b1652d7f3aa18))
* **sdk:** expose authorized session capabilities in C ABI ([#731](https://github.com/dcc-mcp/dcc-cua/issues/731)) ([1a4e133](https://github.com/dcc-mcp/dcc-cua/commit/1a4e133436e3538f5923291f6469af6443ffe3ca))
* **windows,sdk:** add streaming pointer/key reflex primitives and 4ms frame clamp ([#744](https://github.com/dcc-mcp/dcc-cua/issues/744)) ([770a8e0](https://github.com/dcc-mcp/dcc-cua/commit/770a8e071f4113b09c0fd827f868157ac86c7d73))
* **windows,sdk:** resolve Start Menu .lnk targets, reparent launched apps to explorer.exe, and add Start Menu launcher fallback ([#737](https://github.com/dcc-mcp/dcc-cua/issues/737)) ([6e52ed4](https://github.com/dcc-mcp/dcc-cua/commit/6e52ed4c5ccf3a88befa7a86435be04416dbd708))


### Bug Fixes

* bind takeover evidence to the session ([99e1b6f](https://github.com/dcc-mcp/dcc-cua/commit/99e1b6f828d16bcf607596c35823b83790fcaa74))
* **cursor:** tighten role kind, pin parity, and takeover sentinel validation ([711f2df](https://github.com/dcc-mcp/dcc-cua/commit/711f2dffcf66b40cee4190bf004030bbf961a9b2))
* deduplicate DCC Buddy takeover feedback ([#725](https://github.com/dcc-mcp/dcc-cua/issues/725)) ([ba6e04c](https://github.com/dcc-mcp/dcc-cua/commit/ba6e04c13a29e6200943dcfbfce2d5f9e9885db2))
* **e2e:** match invalid_request wire code on active resume_session ([ac58a03](https://github.com/dcc-mcp/dcc-cua/commit/ac58a0362add3746e28e4640049c177e5aa790fb))
* grant exact foreground activation before focus attach ([43ac294](https://github.com/dcc-mcp/dcc-cua/commit/43ac29452bb050d073ce710c938ea70be71c4231))
* **host,cli,e2e:** harden takeover lease cleanup and resume handoff ([4852ab9](https://github.com/dcc-mcp/dcc-cua/commit/4852ab999a80a7e45f46e77eee6c14db2df72097))
* **host,cli:** resolve handoff review findings and linux dead-code lint ([db4cd39](https://github.com/dcc-mcp/dcc-cua/commit/db4cd399e07386a338ac0056235d9ab71fe6f121))
* **host:** satisfy rust layout gate in human_takeover ([d3d67ad](https://github.com/dcc-mcp/dcc-cua/commit/d3d67ad681b8b069edca1ccaf31a0aa17a946b42))
* isolate human takeover in CI without weakening defaults ([14556b5](https://github.com/dcc-mcp/dcc-cua/commit/14556b55f9f7abaeb18b42c048a65ebfe0adc83d))
* **perception:** deserialize capabilities from owned JSON ([5589f0d](https://github.com/dcc-mcp/dcc-cua/commit/5589f0d060d7d8cbc9cae82d09a85f73ad8f149e))
* **perception:** gate optional feature in CI and widen event key bound ([35b07a4](https://github.com/dcc-mcp/dcc-cua/commit/35b07a40b5d989e3b358ee7dfe3ad524c599219b))
* require an explicit CI takeover opt out ([3764873](https://github.com/dcc-mcp/dcc-cua/commit/3764873d4eec0e262b6f2db43d249f3e4dd20a00))
* require confirmed human input handoff ([a3e155f](https://github.com/dcc-mcp/dcc-cua/commit/a3e155f83db18aa73d8a98599cdd2358e29478a6))
* **sdk,windows:** balance Escape drop, preserve stroke turns, keep Escape polling, and drop redundant deferred close ([5474f00](https://github.com/dcc-mcp/dcc-cua/commit/5474f00aed96b15c78c272230e4f71632378de25))
* **sdk,windows:** resolve callback UAF/deadlock, trajectory clamp panic, and TOCTOU safety findings ([a00f561](https://github.com/dcc-mcp/dcc-cua/commit/a00f561d3b69687cd20684e1a0ce750f3722376a))
* **takeover:** keep paused and desktop handoffs recoverable ([912661e](https://github.com/dcc-mcp/dcc-cua/commit/912661edccd0d5aa944f814ca7f891d78037375f))
* **takeover:** track pointer activity and fail fast in StoppedLatched ([a15ea80](https://github.com/dcc-mcp/dcc-cua/commit/a15ea8058b5a007df67c8e42a90ad6b5f8c72e88))
* **windows:** crop PrintWindow fallback to DWM bounds and recheck stroke waypoints ([2220c8c](https://github.com/dcc-mcp/dcc-cua/commit/2220c8cb22622378b1b90bc55f7bccf0e3c42383))
* **windows:** gate Duration/Instant imports in trajectory.rs to cfg(windows) ([da24a91](https://github.com/dcc-mcp/dcc-cua/commit/da24a91aaf26e648be688129fa676c0fcc25ef98))
* **windows:** keep capture-excluded non-companion overlays fail-closed ([#739](https://github.com/dcc-mcp/dcc-cua/issues/739)) ([f9cc14c](https://github.com/dcc-mcp/dcc-cua/commit/f9cc14c5fdbe149aa658cf7c30cddb0678d0f4ac)), closes [#741](https://github.com/dcc-mcp/dcc-cua/issues/741)
* **windows:** verify click-through WS_EX_LAYERED|WS_EX_TRANSPARENT overlays with WindowFromPoint ([bc6013c](https://github.com/dcc-mcp/dcc-cua/commit/bc6013c8119a0d8b96e758d27162af710723b500))
* **windows:** verify clicks and drag paths under SkyDive-style overlays ([#727](https://github.com/dcc-mcp/dcc-cua/issues/727)) ([a3c4a88](https://github.com/dcc-mcp/dcc-cua/commit/a3c4a8839b48ece7fa10b82a9669c3db08e7e76a))

## [1.37.1](https://github.com/dcc-mcp/dcc-cua/compare/v1.37.0...v1.37.1) (2026-12-30)


### Bug Fixes

* bind Windows accessibility results to the verified window owner ([#713](https://github.com/dcc-mcp/dcc-cua/issues/713)) ([78fe801](https://github.com/dcc-mcp/dcc-cua/commit/78fe801a0bf27a5ad2e477f4e8d0d58c960b93fa))
* retain pending startup cleanup and verify popup focus ([7e9992f](https://github.com/dcc-mcp/dcc-cua/commit/7e9992fa6715d153631e9f828a2fad8968d44ffa))
* update Linux D-Bus dependencies to patched releases ([#719](https://github.com/dcc-mcp/dcc-cua/issues/719)) ([a8d058a](https://github.com/dcc-mcp/dcc-cua/commit/a8d058a50dc9377ca8580470b6427623b1da2106))

## [1.37.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.36.1...v1.37.0) (2026-12-29)


### Features

* **browser-extension:** wire opt-in CDP enhanced methods through host bridge ([#684](https://github.com/dcc-mcp/dcc-cua/issues/684)) ([14fbc82](https://github.com/dcc-mcp/dcc-cua/commit/14fbc82f5ddd1955ef9c6cb1a71afd108a7f166f))
* **input:** add Windows pointer takeover observer and idle-eligibility guard ([#679](https://github.com/dcc-mcp/dcc-cua/issues/679)) ([54d4335](https://github.com/dcc-mcp/dcc-cua/commit/54d4335576666c206389bebe45bb4e991fbe88ac))
* **protocol:** add scoped frame capture contract with guide annotations ([df82fc4](https://github.com/dcc-mcp/dcc-cua/commit/df82fc4f93fdd57b49dc4ace1adee223884e1938))
* **protocol:** expose scoped frame capture contract with authorized guide annotations ([9e1fd6c](https://github.com/dcc-mcp/dcc-cua/commit/9e1fd6c58f3d39b090c74e798be9a207e8bd1e7c))
* report foreground takeover events ([#687](https://github.com/dcc-mcp/dcc-cua/issues/687)) ([cd7f9f9](https://github.com/dcc-mcp/dcc-cua/commit/cd7f9f9397f37c0793db8f0badf2474fa1ff270b))


### Bug Fixes

* ask before remembering exact Maya plugin approvals ([84fde31](https://github.com/dcc-mcp/dcc-cua/commit/84fde3170d5e08434e2276444209f858bc7586d6))
* bound state verification reads and refresh the driver pin ([4ea6b6d](https://github.com/dcc-mcp/dcc-cua/commit/4ea6b6da8486e25bea060564af0aca840a4c886d))
* **browser:** allow authorized owned-browser recording ([#685](https://github.com/dcc-mcp/dcc-cua/issues/685)) ([25fc1cb](https://github.com/dcc-mcp/dcc-cua/commit/25fc1cb3c4063d49869aa86166241deca99c127c))
* **cli,core:** satisfy rust layout gate for termination tests and lib.rs ([2e0e653](https://github.com/dcc-mcp/dcc-cua/commit/2e0e653129d299fb0d85c3373ab379d951f33e40))
* **core,cli:** classify terminate ownership, selector ambiguity, missing target, and input failures ([417d16a](https://github.com/dcc-mcp/dcc-cua/commit/417d16a9e62becb41a72147ff6938a44bbdfd498))
* **core:** confirm no session exists on pre-session startup rejection ([#670](https://github.com/dcc-mcp/dcc-cua/issues/670)) ([be6a7ab](https://github.com/dcc-mcp/dcc-cua/commit/be6a7abf94cc8656c560dfeacbb07349c651133c))
* honor explicit file-specific Maya plugin preferences ([#709](https://github.com/dcc-mcp/dcc-cua/issues/709)) ([3e2f5fb](https://github.com/dcc-mcp/dcc-cua/commit/3e2f5fb1f30b89507926f5818a3cd5d201f6c9a6))
* invalidate stale Qt captures when widget identity changes ([#697](https://github.com/dcc-mcp/dcc-cua/issues/697)) ([9960684](https://github.com/dcc-mcp/dcc-cua/commit/9960684ae8a23664ea45aae3f18d6dddc0591021))
* keep typed extension failures and support detached updates ([6263467](https://github.com/dcc-mcp/dcc-cua/commit/6263467196a60fc4a1598574e8f17a75c93aa58c))
* **live-observation:** report explicit scoped frame status for portable and x11 frames ([de3d3a7](https://github.com/dcc-mcp/dcc-cua/commit/de3d3a77e5c38c0aced3baca08a7d0a0a4b4229b))
* **live-observation:** use WindowTarget pid and window_id fields on linux ([14b9f15](https://github.com/dcc-mcp/dcc-cua/commit/14b9f15a62ce7ea61d3713562eec6563efda78f2))
* map Driver 0.88 window refusals to recovery states ([f5a39dc](https://github.com/dcc-mcp/dcc-cua/commit/f5a39dce502cc99dac6753c0aca806b1484aa3aa))
* normalize native release notes during branch refresh ([#707](https://github.com/dcc-mcp/dcc-cua/issues/707)) ([6f5d85b](https://github.com/dcc-mcp/dcc-cua/commit/6f5d85b96e4ce8f0f7408ce1896177f93a61a590))
* **policy:** isolate CUA enforcement environment ([52bf9b9](https://github.com/dcc-mcp/dcc-cua/commit/52bf9b9ca504d0e7bbf13698a6a924d388224389))
* preserve bounded state verification and checked X11 frame delivery ([464ac04](https://github.com/dcc-mcp/dcc-cua/commit/464ac042ae1e1beebfacad19d0d1b0a25fc3a2f1))
* preserve cancellation and recheck Qt helper exclusions ([709a62c](https://github.com/dcc-mcp/dcc-cua/commit/709a62cf544a33fb331045df1467cc2aa01f3793))
* preserve stage delivery evidence across journal reloads ([#694](https://github.com/dcc-mcp/dcc-cua/issues/694)) ([4b3f9aa](https://github.com/dcc-mcp/dcc-cua/commit/4b3f9aa8bf730ea35ccb07213441199b1bee460d))
* prevent replay while external app delivery is pending ([#695](https://github.com/dcc-mcp/dcc-cua/issues/695)) ([6095a79](https://github.com/dcc-mcp/dcc-cua/commit/6095a797b85d06ddea21172dc8a61ab67cedccc2))
* recheck foreground after exact window restoration ([416cd8d](https://github.com/dcc-mcp/dcc-cua/commit/416cd8dc5ce5e6a56603fb742ee5401b12199b10))
* recheck presentation capture authorization before publication ([#705](https://github.com/dcc-mcp/dcc-cua/issues/705)) ([8f32a91](https://github.com/dcc-mcp/dcc-cua/commit/8f32a914846b813290e1c5e129f3a0a2099089a1))
* require concrete Windows session identity for desktop leases ([#696](https://github.com/dcc-mcp/dcc-cua/issues/696)) ([8cdf34c](https://github.com/dcc-mcp/dcc-cua/commit/8cdf34cbfec97cc10393dcbc188607e19eef3569))
* require explicit companion selection before startup ([f1890ae](https://github.com/dcc-mcp/dcc-cua/commit/f1890ae6c2df8f4900941096f90ddbc3453d2ba9))
* **scoped-frame:** enforce layout gate, revocation recheck, and clean host metadata ([3c5c226](https://github.com/dcc-mcp/dcc-cua/commit/3c5c226d9c681924670c46eea74a08e40be012e1))
* **scoped-frame:** prefer live_frame_sequence/captured_at_ms and clean-fallback invalid auth ([aa4e763](https://github.com/dcc-mcp/dcc-cua/commit/aa4e7637f52475aafb5a366187a8505795d6e6ed))
* **scoped-frame:** read authoritative window_dpi, capture_generation, and live frame metadata ([9b65f40](https://github.com/dcc-mcp/dcc-cua/commit/9b65f40d4480d0c14396ee3002966466381d1f9c))
* **scoped-frame:** stabilize target generation, detect invisible guide layers, and wire host presentation snapshots ([96d7f6e](https://github.com/dcc-mcp/dcc-cua/commit/96d7f6e82476c8d015b6850e5256d4a5b7aec3b7))
* **scoped-frame:** validate guide payload only when compositing ([058d007](https://github.com/dcc-mcp/dcc-cua/commit/058d0074d05dacb152b0325bd8696b17b3cbc12f))
* simplify role matching and sync upstream platform fixes ([8a4d690](https://github.com/dcc-mcp/dcc-cua/commit/8a4d69075f6d71a39de8939c4e0c86e44a41ddc9))
* **tests:** align terminate mock inventory and e2e error code ([b22cf76](https://github.com/dcc-mcp/dcc-cua/commit/b22cf76179215e3b8c32fb5df62b4f5c2f079b01))
* **tests:** use object bounds and minimized fields in terminate fixture ([26b14cc](https://github.com/dcc-mcp/dcc-cua/commit/26b14cc9bfcdf266f234f8fa9cb7052502136795))
* update audited dependencies and preserve verified release discovery ([#704](https://github.com/dcc-mcp/dcc-cua/issues/704)) ([52ce3a9](https://github.com/dcc-mcp/dcc-cua/commit/52ce3a9930ac6de6e1f61826606243cd37fe7070))
* update the locked cookie dependency to 0.18.3 ([#703](https://github.com/dcc-mcp/dcc-cua/issues/703)) ([99aabb3](https://github.com/dcc-mcp/dcc-cua/commit/99aabb31f1a669b5c53d368fab0085f6a01c87fd))
* verify empty Qt helpers before excluding occlusion ([4d36de5](https://github.com/dcc-mcp/dcc-cua/commit/4d36de56dce98c9d1c5bee07ff4ebd5a77d96810))
* verify Qt helper coverage and restored window ownership ([#708](https://github.com/dcc-mcp/dcc-cua/issues/708)) ([9576ffc](https://github.com/dcc-mcp/dcc-cua/commit/9576ffc02a7b91050bfca9092674e20d1f5460b0))
* wait for Blender save acknowledgement before capture ([970e068](https://github.com/dcc-mcp/dcc-cua/commit/970e068a7da894d98c3406c00af448926b2e3667))
* wait for the release PR to report its refreshed head ([#710](https://github.com/dcc-mcp/dcc-cua/issues/710)) ([640cec3](https://github.com/dcc-mcp/dcc-cua/commit/640cec392b1b338b40f39f300877230a94fc7c72))
* **windows:** clarify point rejection hints when window check is clear ([b96bd37](https://github.com/dcc-mcp/dcc-cua/commit/b96bd3740af1d9cac18783191c1ce31975e73698))
* **windows:** preserve sanitized hit-test diagnostics on target_not_visible failure ([#676](https://github.com/dcc-mcp/dcc-cua/issues/676)) ([c47f4d3](https://github.com/dcc-mcp/dcc-cua/commit/c47f4d34220793c33b09c02b4ebbd90e3cfc1806))
* **windows:** resolve child `#32768` menu owners and bound visible desktop captures ([#668](https://github.com/dcc-mcp/dcc-cua/issues/668)) ([b928f42](https://github.com/dcc-mcp/dcc-cua/commit/b928f4253ec55276c22326ba79884d8a025c06e1))


### Performance Improvements

* adopt Driver 0.88 and avoid redundant live frame work ([15c8079](https://github.com/dcc-mcp/dcc-cua/commit/15c807973fef02237abab0c4614bf244750101cf))
* adopt upstream native frame capture in Driver 0.88.2 ([4116f20](https://github.com/dcc-mcp/dcc-cua/commit/4116f20b3867ccc9ea4073b49762b94d6eafc4e6))
* adopt upstream Windows DXGI buffer reuse ([2de0820](https://github.com/dcc-mcp/dcc-cua/commit/2de0820659d82a41dad824dfb09976f1ea0fb59b))
* **showcase:** parallelize NV12 conversion and add unscaled 1:1 fast path ([#672](https://github.com/dcc-mcp/dcc-cua/issues/672)) ([eac6f1b](https://github.com/dcc-mcp/dcc-cua/commit/eac6f1bcf07ffcb3936da09f7f92a31e1447e106))

## [1.36.1](https://github.com/dcc-mcp/dcc-cua/compare/v1.36.0...v1.36.1) (2026-12-25)


### Bug Fixes

* avoid hover double scaling and bind zoom cache to observation id ([b093f5f](https://github.com/dcc-mcp/dcc-cua/commit/b093f5fe2156631e3380aca8bc400090c99c7929))
* classify application launch failures ([3ab8dcc](https://github.com/dcc-mcp/dcc-cua/commit/3ab8dccaee1dc97519ce53d47db29cf9fa3f03c7))
* **linux:** route foreground move via overlay hover and handle headless hover guard ([46b5520](https://github.com/dcc-mcp/dcc-cua/commit/46b55205a185c6cdbec3c1c5d9f87f94bdd4db20))
* preserve launch diagnostics and recovery on latest main ([a609df0](https://github.com/dcc-mcp/dcc-cua/commit/a609df053efe3488eab314d656845cf27f3243aa))
* scope CI checks and verify assets before release ([#662](https://github.com/dcc-mcp/dcc-cua/issues/662)) ([f4ead67](https://github.com/dcc-mcp/dcc-cua/commit/f4ead67f6fa07b4262e79c785dc7072a9cd2278b))


### Performance Improvements

* offer latest frames to the software encoder on demand ([#664](https://github.com/dcc-mcp/dcc-cua/issues/664)) ([579b3eb](https://github.com/dcc-mcp/dcc-cua/commit/579b3ebffa00d0df330f460e019da222030532de))
* profile Windows pixel capture and batch click latency ([#663](https://github.com/dcc-mcp/dcc-cua/issues/663)) ([10e6596](https://github.com/dcc-mcp/dcc-cua/commit/10e659614886a7b0b294be6e08847c3a91884223))

## [1.36.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.35.0...v1.36.0) (2026-12-24)


### Features

* add Linux X11 live observation ([#639](https://github.com/dcc-mcp/dcc-cua/issues/639)) ([a07d2c2](https://github.com/dcc-mcp/dcc-cua/commit/a07d2c2d4b0dbd02e9d8a28595ea5d01990f638c))
* expose Windows keyboard mappings and guarded modifier gestures ([71de33f](https://github.com/dcc-mcp/dcc-cua/commit/71de33fb39ddbdbc5ace3de3f8d5c69b798e3788))
* support guarded hover without clicks on Windows ([1d9f62e](https://github.com/dcc-mcp/dcc-cua/commit/1d9f62ef28b1bf816a012dc03b0a1c068a89cc3b))
* **windows:** support guarded Shift + left drag in pixels_only ([85fc72d](https://github.com/dcc-mcp/dcc-cua/commit/85fc72d7b2a86094b580b67a514520b4359aafb2))
* **windows:** support guarded Shift + left drag in pixels_only ([7d9f958](https://github.com/dcc-mcp/dcc-cua/commit/7d9f9585f1097ef3343c4ac4ab40d671360e64bf))


### Bug Fixes

* allow a bounded wait for Windows accessibility snapshots ([#650](https://github.com/dcc-mcp/dcc-cua/issues/650)) ([87ffb18](https://github.com/dcc-mcp/dcc-cua/commit/87ffb183a9532ad4af4b07e90c72201fc43073b7))
* bound DCC-CUA update checks and release discovery ([efcc676](https://github.com/dcc-mcp/dcc-cua/commit/efcc67624e1042386a1aa7efee7a2257b722e067))
* bound runtime discovery and stop at the first complete release ([3469871](https://github.com/dcc-mcp/dcc-cua/commit/346987152c942001f2e60b889648624f0b2a808c))
* **browser-extension:** verify native host executable exists and refresh stale paths ([#660](https://github.com/dcc-mcp/dcc-cua/issues/660)) ([1cd64d0](https://github.com/dcc-mcp/dcc-cua/commit/1cd64d0f740095ebaed45aa19b5d5fda79c547e8))
* **core:** drop deprecated capture_scope from start_session calls ([deb3bf6](https://github.com/dcc-mcp/dcc-cua/commit/deb3bf676d7854e5aa90fa6fa289eead977d7bfc))
* emit extended scan codes for the left Windows key ([d36e2e6](https://github.com/dcc-mcp/dcc-cua/commit/d36e2e62d36d9652fab8fa0e47ede9207610a9ef))
* **host:** keep Shift drag within pointer grant and Windows pixels_only ([c4394e9](https://github.com/dcc-mcp/dcc-cua/commit/c4394e95cd61b3140f842299739eb966db76f381))
* **host:** scope Shift drag confirmation exemption to Windows pixels_only ([14333b8](https://github.com/dcc-mcp/dcc-cua/commit/14333b86a6f59862c720fd1b197b502c6cb0be2f))
* integrate guarded Shift drag and scope Windows modifier tests ([2c28a4c](https://github.com/dcc-mcp/dcc-cua/commit/2c28a4c247883462aa3e710c8868be813890f901))
* support Windows shortcuts and guarded modifier gestures ([34c9cfd](https://github.com/dcc-mcp/dcc-cua/commit/34c9cfdd8c8b0d6849088bb729f06d9283156b96))
* verify input through disabled transparent overlays on Windows ([f65f6f7](https://github.com/dcc-mcp/dcc-cua/commit/f65f6f7afd09edd92f725cc059966b8db0173504))
* verify Windows input through disabled transparent overlays ([eea7712](https://github.com/dcc-mcp/dcc-cua/commit/eea7712c44e51641147f915417116599bedd9a6f))
* **windows:** gate Shift drag helper import on Windows ([73cc053](https://github.com/dcc-mcp/dcc-cua/commit/73cc053adf7023fcbe8cbf380d5efe809073f221))
* **windows:** keep skipped held modifiers out of cleanup diagnostics ([ca6dec0](https://github.com/dcc-mcp/dcc-cua/commit/ca6dec0769b30a340f0845d14d6619093d4997dc))
* **windows:** normalize timeline modifier aliases and preserve held modifiers ([358535d](https://github.com/dcc-mcp/dcc-cua/commit/358535d3d563b57332c1ee68e94b194ce982b52b))
* **windows:** report unreleased modifiers after partial cleanup ([36be3b3](https://github.com/dcc-mcp/dcc-cua/commit/36be3b37e9085c2dcf3c1c3de38a27890be4332b))
* **windows:** trim modifier names in timeline recording and align move schema ([e826653](https://github.com/dcc-mcp/dcc-cua/commit/e82665378506bbb4bfa469ef6f52a130ad7d99aa))


### Performance Improvements

* **core:** offer sequence-only live observation wake hints ([#643](https://github.com/dcc-mcp/dcc-cua/issues/643)) ([0c6e95a](https://github.com/dcc-mcp/dcc-cua/commit/0c6e95a313524b323649a45b1e2790c3e20c4891))
* **host:** account for pre-dispatch cost in pixels_only click timing ([#645](https://github.com/dcc-mcp/dcc-cua/issues/645)) ([75a9885](https://github.com/dcc-mcp/dcc-cua/commit/75a9885990044067cc1155c36e99dd34b9a72f12))
* **shm:** add nonblocking latest-frame mailbox offers ([3fb72fa](https://github.com/dcc-mcp/dcc-cua/commit/3fb72faa7bab8dedc35e6b56eb0267a7133ed1db))
* **shm:** add nonblocking latest-frame mailbox offers ([eebe97a](https://github.com/dcc-mcp/dcc-cua/commit/eebe97aa5f73a554705901116c4b1f815a7437a6))

## [1.35.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.34.0...v1.35.0) (2026-12-21)


### Features

* **host:** preserve remote desktop lease continuity ([f5e23f0](https://github.com/dcc-mcp/dcc-cua/commit/f5e23f03bf7dc54cd3ea726c4d02598494b99f95))
* **mcp-http:** harden loopback /mcp headers and add server/discover ([42c5dd2](https://github.com/dcc-mcp/dcc-cua/commit/42c5dd2bb4dfbe90507623b694283a7d5390a1a4))
* **mcp-http:** harden loopback /mcp headers and add server/discover ([42c5dd2](https://github.com/dcc-mcp/dcc-cua/commit/42c5dd2bb4dfbe90507623b694283a7d5390a1a4))
* **mcp-http:** harden loopback /mcp headers and add server/discover ([065d31c](https://github.com/dcc-mcp/dcc-cua/commit/065d31c9234efad4de58dda7d59ded278a91f2e0))


### Bug Fixes

* **cua:** close remaining post-alt-tap state gaps ([0a9cfb6](https://github.com/dcc-mcp/dcc-cua/commit/0a9cfb6a733f9ad5e85fb922c4a9c79adec3381e))
* **mcp-http:** address follow-up review findings for 2026-07-28 results ([371d105](https://github.com/dcc-mcp/dcc-cua/commit/371d105c099e27643d829093973386175dfc6452))
* **mcp-http:** align discover schema and loopback bind/host validation ([e4f689a](https://github.com/dcc-mcp/dcc-cua/commit/e4f689ada4d424e20fbe87565ff993fc62ace960))
* **mcp-http:** clear per-request state and pre-acquire all batch writer turns ([7daba83](https://github.com/dcc-mcp/dcc-cua/commit/7daba838f232960a987800b00b17168807b39e05))
* **mcp-http:** gate window-turn helpers to windows for non-windows builds ([a105aba](https://github.com/dcc-mcp/dcc-cua/commit/a105aba9d55f57b2378825295c5f98101a0c0682))
* **mcp-http:** harden shared sessionless session lifecycle and isolation ([54e5b56](https://github.com/dcc-mcp/dcc-cua/commit/54e5b562e75dd59b180e12261c1fa4bd06ea4582))
* **mcp-http:** reject oversized headers and keep discover stateless ([2408fd9](https://github.com/dcc-mcp/dcc-cua/commit/2408fd9f75a57cfbd71e63a3617693f34ec30c18))
* **mcp-http:** resolve review findings on version errors and sessionless state ([405e96c](https://github.com/dcc-mcp/dcc-cua/commit/405e96cf2171d9d9f4fa5d71b3ed7fbe0b5b789f))
* retain safe dual-display worker failure diagnostics ([bb0a4c1](https://github.com/dcc-mcp/dcc-cua/commit/bb0a4c12e0638dbb7a313378b0a9b8e679ac5ea6))

## [1.34.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.33.0...v1.34.0) (2026-12-20)


### Features

* **browser-extension:** track and safely close task-created tabs ([d6ed728](https://github.com/dcc-mcp/dcc-cua/commit/d6ed7287da7eaebe9301bca2bef8af95b923634e))
* **browser-extension:** track and safely close task-created tabs ([64e6a20](https://github.com/dcc-mcp/dcc-cua/commit/64e6a20cfdca000d90ceaea0c73da25d5d8be8b2))
* import and compare local latency benchmark snapshots ([308dbc5](https://github.com/dcc-mcp/dcc-cua/commit/308dbc5471bfe216cf06caa3b423eb916ce33500))
* import and compare local latency benchmark snapshots ([cc66921](https://github.com/dcc-mcp/dcc-cua/commit/cc6692179155e1c8f43f69c9863991b2d2a1d2b8))
* **perf:** add FrameGate dirty-rect suppressor, FastPath, WIC JPEG, and zero-alloc pinned clicks ([93f88b0](https://github.com/dcc-mcp/dcc-cua/commit/93f88b071c54ac3545d6338b7a8ab9ab4720cee5))
* report verified input to Agent Buddy ([b7558ed](https://github.com/dcc-mcp/dcc-cua/commit/b7558edb036c214b5518e6f0108fabf18930b62a))
* report verified input to Agent Buddy ([#611](https://github.com/dcc-mcp/dcc-cua/issues/611)) ([b7558ed](https://github.com/dcc-mcp/dcc-cua/commit/b7558edb036c214b5518e6f0108fabf18930b62a))
* run CUA and StageCut on a private X11 display ([b17da6a](https://github.com/dcc-mcp/dcc-cua/commit/b17da6a227732792500d4476bbfd516ee0365608))
* run CUA and StageCut on a private X11 display ([#612](https://github.com/dcc-mcp/dcc-cua/issues/612)) ([b17da6a](https://github.com/dcc-mcp/dcc-cua/commit/b17da6a227732792500d4476bbfd516ee0365608))
* **windows:** add BackgroundFirst execution router, isolated Win32 desktop wrapper, virtual session capability probe, and DisplayKeepAwakeGuard ([7bf7258](https://github.com/dcc-mcp/dcc-cua/commit/7bf7258bde679795848367fec33b87f9156a7d8f))


### Bug Fixes

* **browser-extension:** enforce tab cleanup authorization and pairing isolation ([b25969f](https://github.com/dcc-mcp/dcc-cua/commit/b25969ff5d6ab5cfcc2aa2adfc073681c42780c5))
* **browser-extension:** require trusted authorization for tab control ([faf62b3](https://github.com/dcc-mcp/dcc-cua/commit/faf62b34fe43cfcd75aa00cc2eb7355300e00e8d))
* **ci:** migrate VX actions to vx-org v0.9.40 ([3a2b275](https://github.com/dcc-mcp/dcc-cua/commit/3a2b275a9e9af6bf3bbd190d5fc979de2acf4755))
* **ci:** migrate VX toolchain to vx-org v0.9.40 ([1a8a43d](https://github.com/dcc-mcp/dcc-cua/commit/1a8a43d365456ba61610cbf7edda02f457bc449a))
* **ci:** pin reusable toolchain workflow to resolvable commit ([6c50676](https://github.com/dcc-mcp/dcc-cua/commit/6c506768899c8ba80c18b4b578d5cf636e03920c))
* clarify owned browser task recovery contract ([a9e4334](https://github.com/dcc-mcp/dcc-cua/commit/a9e4334999dc2ab532c3e89991e437145093bb8a))
* clarify unscoped CLI capability metadata ([1268a8e](https://github.com/dcc-mcp/dcc-cua/commit/1268a8e8e23061c312a44cdb31bd438281a6eb24))
* clear CI formatting and clippy failures ([422bf58](https://github.com/dcc-mcp/dcc-cua/commit/422bf583fb4bc1a2d4070bec9bf7f7d5ed2b69d1))
* **core,windows:** raise execution_frame exposure z-order traversal bound from 512 to 4096 ([7aca1d7](https://github.com/dcc-mcp/dcc-cua/commit/7aca1d761770a0ef302d26effd6de40779bc7042))
* direct window-rejected global tools to the global route ([1ff128c](https://github.com/dcc-mcp/dcc-cua/commit/1ff128c5c9fe0100f9db348ae02b1fd3226aa837))
* explain unsupported one-shot tool routes ([ce2a52e](https://github.com/dcc-mcp/dcc-cua/commit/ce2a52ecd13607d852c7ed0c9895815776296bca))
* explain unsupported one-shot tool routes ([12acf14](https://github.com/dcc-mcp/dcc-cua/commit/12acf1448b7f175043ddb3d7dc574360dc4889e9))
* fail closed on incomplete Windows UIA snapshots ([36d32a9](https://github.com/dcc-mcp/dcc-cua/commit/36d32a90b0d15d9c9b8be9072c4852b10fbfcdf7))
* handle partial reads in update test server ([f1b2ab9](https://github.com/dcc-mcp/dcc-cua/commit/f1b2ab91f87f3408a73d39a23834121cdd0a8b8f))
* harden coalesced key sequences and shared mailbox atomics ([08e11cc](https://github.com/dcc-mcp/dcc-cua/commit/08e11cc07d5a9f0730c353ec6f9d6001517a2a5b))
* harden optimized input and capture paths ([e4e91f1](https://github.com/dcc-mcp/dcc-cua/commit/e4e91f148c1b9662cef9ca4adc21bdc27d696ac9))
* **host:** finish batch computer-use errors safely ([3bdbb0a](https://github.com/dcc-mcp/dcc-cua/commit/3bdbb0a047fe3eabd3b514b97780237e72524dd9))
* include private display tests in the policy step list ([53941c0](https://github.com/dcc-mcp/dcc-cua/commit/53941c01751eb95580b41ef317748ed2fa5bb327))
* preserve dedicated tool rejection guidance ([f8bb16a](https://github.com/dcc-mcp/dcc-cua/commit/f8bb16a17aaf63df684b2b90d36fa71df7359489))
* preserve UIA fallback for native Edit preflight ([53be900](https://github.com/dcc-mcp/dcc-cua/commit/53be900acdd537222e2a712f12243d506317d5a5))
* preserve UIA routing for related popup edits ([07d0309](https://github.com/dcc-mcp/dcc-cua/commit/07d0309c79cc715ab1003308b21719345a7b023d))
* preserve Windows UIA snapshot compatibility ([13d82f1](https://github.com/dcc-mcp/dcc-cua/commit/13d82f10e3db81edbb99204a0eac4768bd59362d))
* reject incomplete or misdirected named control readbacks ([3426e01](https://github.com/dcc-mcp/dcc-cua/commit/3426e010e48ca199ec046ef5e170c4bdd6ecac47))
* reject incomplete or misdirected named control readbacks ([f26e10f](https://github.com/dcc-mcp/dcc-cua/commit/f26e10f5d86ffbd9f6a3fd221c66183d5f7b2b58))
* reject partial Windows control trees before and after input ([d96394e](https://github.com/dcc-mcp/dcc-cua/commit/d96394e8d7603e901db5919d1e69825ab10e509a))
* remove redundant benchmark mutability ([333ddb3](https://github.com/dcc-mcp/dcc-cua/commit/333ddb3931ec5a22b32cfe5781ebc127ec0f2f3d))
* **shm,host:** order mailbox dirty reads and drop unreachable batch branch ([9a7612b](https://github.com/dcc-mcp/dcc-cua/commit/9a7612bc5e39206b6d82bfea77d8281a25817c56))
* synchronize browser readiness policy step contract ([e960003](https://github.com/dcc-mcp/dcc-cua/commit/e960003999b419a58a9a022c8dfb9c3678cd7c37))
* synchronize CI workflow contract digest ([49f372d](https://github.com/dcc-mcp/dcc-cua/commit/49f372d6b917ec121902136fc3edbfed9695996a))
* tighten input proof and fence validation ([50db168](https://github.com/dcc-mcp/dcc-cua/commit/50db168e686eea4598863b483a8fb2cbfcb69eae))
* unify native tool routing diagnostics ([0ac9b95](https://github.com/dcc-mcp/dcc-cua/commit/0ac9b95cec6645e02e5b2dabce853a21b341c28c))
* validate update assets and preserve failure diagnostics ([823eba0](https://github.com/dcc-mcp/dcc-cua/commit/823eba02939d76ef7b5025fb367a59ce5d87e9d7))
* validate update assets and preserve failure diagnostics ([952fed3](https://github.com/dcc-mcp/dcc-cua/commit/952fed3a24589524f87b4b70442f578fa84a633b))
* verify transparent overlays on exact Windows frames ([e1de17e](https://github.com/dcc-mcp/dcc-cua/commit/e1de17e95c6f347c618be177e87bb5dac715098f))
* verify transparent overlays on exact Windows frames ([#610](https://github.com/dcc-mcp/dcc-cua/issues/610)) ([e1de17e](https://github.com/dcc-mcp/dcc-cua/commit/e1de17e95c6f347c618be177e87bb5dac715098f))
* **windows:** allow verified disabled topmost click-through overlays ([f23c2d5](https://github.com/dcc-mcp/dcc-cua/commit/f23c2d5030163a1f7113e46df4be7e012b02e82a))
* **windows:** allow verified disabled topmost click-through overlays ([a1accaa](https://github.com/dcc-mcp/dcc-cua/commit/a1accaa294b6d6f8031a82631f44bcfa32ba5c64))
* **windows:** populate overlap_refusal on batch key_sequence errors after rebase ([45d9073](https://github.com/dcc-mcp/dcc-cua/commit/45d9073fa8923e8eeeb474f27b2301d74ce75e96))
* **windows:** restrict topmost overlay exemption ([79baa03](https://github.com/dcc-mcp/dcc-cua/commit/79baa03756cf6107e48fa094288c0576ae51afd1))


### Performance Improvements

* add Skydive-inspired 4-lane digest, Notify interrupts, SHM mailbox, and WGC timeout refresh ([0ab6c60](https://github.com/dcc-mcp/dcc-cua/commit/0ab6c6065a0a1c31d3ff586c0d498dfd01c436fa))
* **bench,windows:** cache WIC factory, add CI headless benchmarks, and archive RTX 5080 results ([f47cce0](https://github.com/dcc-mcp/dcc-cua/commit/f47cce069c98ddb4508499f00444507c32ab3f10))
* **cua,showcase:** add FrameSignal, NV12/MF GPU encoder discovery, DisplayFrameFence, recording backpressure, and compositor animation layer ([d8a27b4](https://github.com/dcc-mcp/dcc-cua/commit/d8a27b4704b497c720bee2dffdcc27aad2b0b663))
* **cua,windows,showcase:** add HighResTimer, fast intra-sequence kernel fence, parallel I420, numpad keys, and execute_batch task-auth support ([df8c8d6](https://github.com/dcc-mcp/dcc-cua/commit/df8c8d656ee6441c1fecc919f721422d9c0f6886))
* **cua,windows,showcase:** skip disjoint DWM ALPC in exposure/visible_capture, hoist batch overlay yield, and parallelize scaled I420 ([20e397a](https://github.com/dcc-mcp/dcc-cua/commit/20e397a27f996540da8e5616cd6f607e36f4492a))
* **cua,windows:** coalesce execute_batch key_sequence runs, halve cached WTS RPCs, use high-res capture retry timer, and self-heal execution frame z-order ([41adb50](https://github.com/dcc-mcp/dcc-cua/commit/41adb5030cdb5adb4d447467bd51bd08142694d8))
* **cua,windows:** optimize capture identity/I420/OpenH264 and support passive topmost click-through overlays for pointer and keyboard ([4dc35d0](https://github.com/dcc-mcp/dcc-cua/commit/4dc35d04dda41bb96023d9d033f07f47146be4e1))
* isolate native Edit delivery from UIA verification ([2ca291e](https://github.com/dcc-mcp/dcc-cua/commit/2ca291e12f01690b042a48632be286ed574a6392))
* isolate native Edit delivery from UIA verification ([f9a5ab2](https://github.com/dcc-mcp/dcc-cua/commit/f9a5ab2af6b2eb5478a35e8f8fc119ff051b5a95))
* low-latency capture/input/SHM/WIC-JPEG optimizations, CI performance benchmarks & pure-CUA Blender showcase ([2f09665](https://github.com/dcc-mcp/dcc-cua/commit/2f09665bb21d0d44fea47a2bc8ea500358d9a771))
* prewarm a clean shell for Windows UIA readback ([411c35b](https://github.com/dcc-mcp/dcc-cua/commit/411c35b9a50912e0d621358f19749574e15ed6fe))
* skip duplicate window captures for snapshot verifiers ([f756bae](https://github.com/dcc-mcp/dcc-cua/commit/f756bae6754a4c66faf4e1eefb6d779a0a5a16ac))
* skip duplicate window captures for snapshot verifiers ([17d2bba](https://github.com/dcc-mcp/dcc-cua/commit/17d2bbaf4a8787a3eae3d1c8453026900185d57c))

## [1.33.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.32.0...v1.33.0) (2026-12-19)


### Features

* distinguish delivery and verified completion in task history ([1a8b612](https://github.com/dcc-mcp/dcc-cua/commit/1a8b612a505f38aaa66f0a89270aa378deb82a21))
* distinguish delivery and verified completion in task history ([20f3bb2](https://github.com/dcc-mcp/dcc-cua/commit/20f3bb2bfc7684794f39360998a7e580a36f9060))

## [1.32.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.31.2...v1.32.0) (2026-12-19)


### Features

* record native input and streamline concurrent window capture ([d1b7b57](https://github.com/dcc-mcp/dcc-cua/commit/d1b7b575c68a5b4d6c8bc8b8f21d2eda11084168))

## [1.31.2](https://github.com/dcc-mcp/dcc-cua/compare/v1.31.1...v1.31.2) (2026-12-18)


### Bug Fixes

* **windows:** classify Maya plug-in trust warnings contextually ([#599](https://github.com/dcc-mcp/dcc-cua/issues/599)) ([946a63d](https://github.com/dcc-mcp/dcc-cua/commit/946a63dc6aa399e3c78909bc687dad515a4309a7))

## [1.31.1](https://github.com/dcc-mcp/dcc-cua/compare/v1.31.0...v1.31.1) (2026-12-18)


### Bug Fixes

* **host:** report effective native action authorization tier ([aca5f64](https://github.com/dcc-mcp/dcc-cua/commit/aca5f649ed300066c88c63cce0eb15cef40c465e))

## [1.31.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.30.1...v1.31.0) (2026-12-16)


### Features

* batch verified window actions and coordinate shared input ([#596](https://github.com/dcc-mcp/dcc-cua/issues/596)) ([33df1f7](https://github.com/dcc-mcp/dcc-cua/commit/33df1f76e2e4c9a6bd8bd19979ce6715973504bc))

## [1.30.1](https://github.com/dcc-mcp/dcc-cua/compare/v1.30.0...v1.30.1) (2026-12-16)


### Bug Fixes

* **host:** suppress buddy reconnect deterministically in unit-test builds ([#594](https://github.com/dcc-mcp/dcc-cua/issues/594)) ([7cb06ad](https://github.com/dcc-mcp/dcc-cua/commit/7cb06add7aeccab860e855d40d50af7beba2d3e8))

## [1.30.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.29.0...v1.30.0) (2026-12-14)


### Features

* **capture:** add WGC WARP fallback, 1ms timer pacing, and cross-platform sandbox guidance ([#585](https://github.com/dcc-mcp/dcc-cua/issues/585)) ([b49e66f](https://github.com/dcc-mcp/dcc-cua/commit/b49e66f852f52cbd3fc8de0f4261f10506e99f6f))

## [1.29.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.28.0...v1.29.0) (2026-12-13)


### Features

* **browser,host:** add optional tabs-permission list_open_tabs, claim_tab, and activate_tab ([ed4bf37](https://github.com/dcc-mcp/dcc-cua/commit/ed4bf37126dba4d8b6b4608d3813a85de8d3c1ec))
* **capture:** blank-frame quality gate and in-process Qt hook API ([257a38a](https://github.com/dcc-mcp/dcc-cua/commit/257a38ac7c76ce24ff0b070e66130729f7aa3781))
* **cli,host:** add execute_batch, optional semantic accessibility_state_id, and validation hints ([473d7e3](https://github.com/dcc-mcp/dcc-cua/commit/473d7e33451886539aabd9d36c05f1fa6c846eba))
* **host,win:** add mid-typing focus guard, clipboard-free Unicode SendInput, and Alt-tap fallback ([f12657c](https://github.com/dcc-mcp/dcc-cua/commit/f12657c47d6e3562fc6962236baa3948c218c72a))
* **host,win:** aggregate same-process owned popups and menus into window snapshots ([27d1f32](https://github.com/dcc-mcp/dcc-cua/commit/27d1f32ffa4459cd061f558e97460ddf9165a145))
* **host,win:** bounded timeout for blocking UIA pattern calls with pending state ([fdd24fa](https://github.com/dcc-mcp/dcc-cua/commit/fdd24fa04152643240485498b257af4121ce0ae1))
* **host,win:** mid-typing focus guard, clipboard-free Unicode SendInput, and Alt-tap fallback ([598fc30](https://github.com/dcc-mcp/dcc-cua/commit/598fc302dc0dc437a93aa2d88b9e273f4de2c317))
* prefer background actions and gate physical input by capability ([42f3f41](https://github.com/dcc-mcp/dcc-cua/commit/42f3f414be547a498d49c53f3da07c1606b886c2))
* **protocol,scripts:** separate stage cadence clocks and OBS frame change telemetry ([30483cc](https://github.com/dcc-mcp/dcc-cua/commit/30483cc4d8202c53dde0084ed0ed95502e15e6f2))
* **protocol:** exact-bound Chromium external-app handoff and redacted receipt ([1ea80e2](https://github.com/dcc-mcp/dcc-cua/commit/1ea80e254b796b2bf2840056f84b6b0eb976f9c5))
* **update:** add dcc-mcp-update-policy/v1 persistence and structured update notices ([eade573](https://github.com/dcc-mcp/dcc-cua/commit/eade5736f871bd52493c3052c12e4bac2f28e0f3))
* **update:** harmonize update check/apply CLI grammar and report fields ([7e13fe1](https://github.com/dcc-mcp/dcc-cua/commit/7e13fe18239c55baad728d85ea2bb7e8389b28bb))


### Bug Fixes

* **batch:** address CodeRabbit review feedback on preflight, post-snapshot, and buddy yield ([6aab210](https://github.com/dcc-mcp/dcc-cua/commit/6aab210c55adef5e93a6cadfc184f4a43686b5bb))
* **batch:** address CodeRabbit review findings on PR [#564](https://github.com/dcc-mcp/dcc-cua/issues/564) ([327d74f](https://github.com/dcc-mcp/dcc-cua/commit/327d74fc953b3330162bcbb4e897505ae3abb904))
* **batch:** address follow-up CodeRabbit findings on PR [#564](https://github.com/dcc-mcp/dcc-cua/issues/564) ([68f0b8f](https://github.com/dcc-mcp/dcc-cua/commit/68f0b8fcc010a4eeea6310d6a87c34207232a7ec))
* **batch:** guard second move activation path and preserve post-dispatch conversion details ([5ad0bda](https://github.com/dcc-mcp/dcc-cua/commit/5ad0bda5be53319c8962afc9152679a20ee7bd7f))
* **batch:** preserve first-dispatch receipt, reject mid-batch activation, and add SDK batch tests ([47c2aa4](https://github.com/dcc-mcp/dcc-cua/commit/47c2aa446c3d8c51c978f614045a0723325b6d79))
* bind capture acknowledgements to requests and retry owned window mode drift ([dfdcc05](https://github.com/dcc-mcp/dcc-cua/commit/dfdcc05b3da7158e6fe7a7f42eb7142610a76cfb))
* bound cooperative capture by the publication deadline ([e8ca5fe](https://github.com/dcc-mcp/dcc-cua/commit/e8ca5feb54f5a64db2d9720e16100ec0841d4ed2))
* **browser,host:** address CodeRabbit review feedback for open-tab control ([73cfb6a](https://github.com/dcc-mcp/dcc-cua/commit/73cfb6a486aa260d30d52a6c976118308e831b78))
* **buddy:** align agent-buddy dependency and higher-version eviction ([f1558bf](https://github.com/dcc-mcp/dcc-cua/commit/f1558bf351f35ef3443cf0a9e5f2804f98845417))
* **capture,host:** address CodeRabbit review findings on in-process Qt capture ([40a6077](https://github.com/dcc-mcp/dcc-cua/commit/40a6077c95d2b238d6b966da3cd823b51b7c4f36))
* **capture:** address CodeRabbit review feedback for related popup snapshots ([10da10d](https://github.com/dcc-mcp/dcc-cua/commit/10da10d47c6541de8114d8f7487168caf9777e08))
* **capture:** exclude unowned non-menu WS_POPUP siblings from related popup aggregation ([d69b554](https://github.com/dcc-mcp/dcc-cua/commit/d69b5549295654f29103039d1c892d2eee5c3c5d))
* **cli,host:** select foreground delivery for raw move and zeroize secret on batch queue error ([e855f96](https://github.com/dcc-mcp/dcc-cua/commit/e855f96de385d04fc0ab636cf6db6e81f3a06988))
* combine window acknowledgements with capture deadlines ([270e7a5](https://github.com/dcc-mcp/dcc-cua/commit/270e7a51b2cc37425d80ebd90865f218b3bd8e64))
* **core:** preserve Windows foreground Unicode typing path in action_dispatch ([6dee2b0](https://github.com/dcc-mcp/dcc-cua/commit/6dee2b01160d4d6cb8f98f946730c90143b44bf8))
* **core:** thread preserve_batch_observation through guarded_unix_action ([9977c03](https://github.com/dcc-mcp/dcc-cua/commit/9977c037118c5b217f7d1481b6268651d7ca6885))
* **file-dialog:** align core precedence, pre-order DFS traversal, native Edit fallback, and trim-before-scalar cap ([f1177e6](https://github.com/dcc-mcp/dcc-cua/commit/f1177e6da0cfab71697ff7546e405faf0f17e8b6))
* **file-dialog:** align live filter read with snapshot filter label ([5f3815b](https://github.com/dcc-mcp/dcc-cua/commit/5f3815bf7b2f382b9bb9a010d000384ded3b7bfe))
* **host,cli:** close interruption races around foreground input ([993768f](https://github.com/dcc-mcp/dcc-cua/commit/993768fc4a6fb1b5e59f3d2c57b25c9afc4f0720))
* **host:** preserve foreground input turn for batched actions ([339e8eb](https://github.com/dcc-mcp/dcc-cua/commit/339e8eb6848303fab6d54efdecb776a56146f61a))
* keep window recording responsive during frame waits ([5038cb9](https://github.com/dcc-mcp/dcc-cua/commit/5038cb96953ca0a80022123148e965c1e13df596))
* keep window recording responsive during frame waits ([12511d4](https://github.com/dcc-mcp/dcc-cua/commit/12511d445867a3fb16ec335bb8fbe3e81af59c66))
* **overlay,fence,config:** address CodeRabbit review findings ([e70dcbf](https://github.com/dcc-mcp/dcc-cua/commit/e70dcbf86c4fa752ecbe157622db3ed04e07d462))
* serialize foreground input across Windows agent hosts ([80c32e4](https://github.com/dcc-mcp/dcc-cua/commit/80c32e441064527e4c23d096df3841ba0fbe14fe))
* **uia:** preserve $pattern variable name in timeout invocation scripts ([aafdf63](https://github.com/dcc-mcp/dcc-cua/commit/aafdf63b3ecc7a5429de010d78e254b46d220586))
* **uia:** use compiled cleanup callback and preserve pending fields in act mode ([5e52641](https://github.com/dcc-mcp/dcc-cua/commit/5e526416f856492807f1a36927c280a679927f5d))
* **update:** gate auto_eligible on active policy, fix skill_sync and prerelease filtering ([23bdc65](https://github.com/dcc-mcp/dcc-cua/commit/23bdc65f69ed0621f7377c76b8740e43ca374464))
* verify native file picker fields by role and class ([1f1686f](https://github.com/dcc-mcp/dcc-cua/commit/1f1686f610bde6d089f832516889701f2f54685a))
* **windows-uia:** allow dead_code on batch_mutated for non-windows targets ([7822435](https://github.com/dcc-mcp/dcc-cua/commit/7822435555dd4bbeb141646ef2b267613cd44579))
* **windows-uia:** preserve batch UIA snapshot across intermediate batch steps ([015970a](https://github.com/dcc-mcp/dcc-cua/commit/015970a9be18d010a65ace9d0ec1e99d18e4a570))
* **win:** gate MAX_RELATED_POPUPS const under cfg(windows) for Linux clippy ([7c8da8a](https://github.com/dcc-mcp/dcc-cua/commit/7c8da8ae900c551320a3acd93e71c9eb0814c36b))


### Performance Improvements

* **overlay,fence:** add adaptive FPS tiering, time-true spring motion, and RDP cadence backoff ([47b3e11](https://github.com/dcc-mcp/dcc-cua/commit/47b3e11118c3cdaf67044f3fbbc4d45b19f5199c))

## [1.28.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.27.0...v1.28.0) (2026-12-12)


### Features

* align companion artwork and browser icons ([dc320f2](https://github.com/dcc-mcp/dcc-cua/commit/dc320f2e0b69c3aae00d362283cb3f84c937460f))

## [1.27.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.26.0...v1.27.0) (2026-12-11)


### Features

* bind companion feedback to dispatched agents ([698c26b](https://github.com/dcc-mcp/dcc-cua/commit/698c26bf7612ad32d7ac8853a0f6e7a6f2bbc35e))
* dismiss recognized welcome screens on scoped window tasks ([3075a87](https://github.com/dcc-mcp/dcc-cua/commit/3075a87d04a22025bf8c7a43e84cc1cc6e895737))
* improve runtime updates and Agent Buddy reuse ([#550](https://github.com/dcc-mcp/dcc-cua/issues/550)) ([08cb8c1](https://github.com/dcc-mcp/dcc-cua/commit/08cb8c1e5a77382a0185168792fbf6bec6357ff3))
* integrate shared companion feedback with current host routes ([73f84a6](https://github.com/dcc-mcp/dcc-cua/commit/73f84a664769a22ee29fdf5961d03c8d1f6040ca))
* manage runtime and agent skill updates ([85f2635](https://github.com/dcc-mcp/dcc-cua/commit/85f2635341818a5a6e65e2abfb8a6979df3c9ade))
* prepare scoped DCC workspaces on interactive startup ([dc673ad](https://github.com/dcc-mcp/dcc-cua/commit/dc673ad3dc1f145f83cbd6e24d9a536e4f8f3749))
* report condition waits to companion ([08023af](https://github.com/dcc-mcp/dcc-cua/commit/08023af53178d2205399be84c8faf799ea4d9a18))
* wire browser tab group lookup into task routes ([ebc3fcb](https://github.com/dcc-mcp/dcc-cua/commit/ebc3fcb04213dedfd797279bd76d9b6d4a1c81d8))


### Bug Fixes

* add actionable guidance for hard-denied semantic actions ([c846a94](https://github.com/dcc-mcp/dcc-cua/commit/c846a9442bf916d8f461330f2eabe543013f912a))
* add actionable guidance for hard-denied semantic actions ([01f0656](https://github.com/dcc-mcp/dcc-cua/commit/01f065632b7ec23952667c86c1aced7bccb256c0))
* attach CUA to the verified companion owner ([95c9494](https://github.com/dcc-mcp/dcc-cua/commit/95c9494928f994f8704d5250ad1f73bc15c84991))
* authorize and recover scoped companion feedback ([9dab086](https://github.com/dcc-mcp/dcc-cua/commit/9dab086b6f2db74c330dadb29e1959ff33df66cb))
* bind companion actions to observed controls ([f6cc881](https://github.com/dcc-mcp/dcc-cua/commit/f6cc881d6fc15e98906ac96085b49885401cd091))
* **ci:** harden windows extraction and macos worker diagnostic ([4683209](https://github.com/dcc-mcp/dcc-cua/commit/468320946af7ffb15ab55a16175fbfb5e801c72b))
* comply with rust source layout policy ([7024c5d](https://github.com/dcc-mcp/dcc-cua/commit/7024c5d0dbef39e2269e00a0eca4267a8e0fa8b8))
* **core,cli:** return typed degradation for standalone skill loads ([9be220e](https://github.com/dcc-mcp/dcc-cua/commit/9be220e4aff8d8f5660074a4a699d5da0e6cb423))
* **core,cli:** return typed degradation for standalone skill loads ([e088d35](https://github.com/dcc-mcp/dcc-cua/commit/e088d357fd5de8ce354d1b32af5996d88f56fd24))
* **core:** fail fast on permanent capture gate open errors ([e1825b9](https://github.com/dcc-mcp/dcc-cua/commit/e1825b993cf7a1030938f346a3959f0209be4756))
* **core:** size capture gate timeout for fence startup ([2b59588](https://github.com/dcc-mcp/dcc-cua/commit/2b5958874fad1fb83b511a2dc663d52a2515f310))
* **core:** size cross-process capture gate timeout for fence startup ([71881cc](https://github.com/dcc-mcp/dcc-cua/commit/71881ccae1c5a343bfa2575d169b0379a476cd2a))
* **cua:** harden scoped snapshot token identity and diff baseline ([bb84f0e](https://github.com/dcc-mcp/dcc-cua/commit/bb84f0e79d10dc1e40497b0e1376cd60032eff2c))
* recover companion leases only on authorized activity ([b58006c](https://github.com/dcc-mcp/dcc-cua/commit/b58006cbec81c9d7909f61679e1e2a90dae936b0))
* reuse installed agent buddy across environments ([2e9e927](https://github.com/dcc-mcp/dcc-cua/commit/2e9e927b6c037c8c5d850b69ddf0c03e29efc7a2))

## [1.26.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.25.0...v1.26.0) (2026-12-10)


### Features

* **cua:** add document-scoped accessibility snapshots and incremental diffing ([#543](https://github.com/dcc-mcp/dcc-cua/issues/543)) ([e0a474c](https://github.com/dcc-mcp/dcc-cua/commit/e0a474c9183a9ad6eaa775a1592a2c3fe3e68f09))
* **cua:** add out-of-process file-dialog discovery and typed upload ([#544](https://github.com/dcc-mcp/dcc-cua/issues/544)) ([fa5e837](https://github.com/dcc-mcp/dcc-cua/commit/fa5e837596339efc53d039ff798ee2af2e7e5b7a))
* **host,mcp-server:** integrate sidecarkit 0.3.0 (watch_parent, is_suppressed) ([#529](https://github.com/dcc-mcp/dcc-cua/issues/529)) ([1ef3f0b](https://github.com/dcc-mcp/dcc-cua/commit/1ef3f0b50b32971a8f929f10d459e8d22afa309f))
* **host:** expose default loopback Streamable HTTP /mcp endpoint and atomic cua-mcp.json discovery ([#531](https://github.com/dcc-mcp/dcc-cua/issues/531)) ([0260521](https://github.com/dcc-mcp/dcc-cua/commit/02605214966d86b9807ee5cd7f5f0ccad29d55a0))
* **host:** migrate from dcc-buddy 0.2.2 to agent-buddy 0.3.0 ([#546](https://github.com/dcc-mcp/dcc-cua/issues/546)) ([a681090](https://github.com/dcc-mcp/dcc-cua/commit/a681090da3cccf8eb06655620e0f70c80e33b88f))


### Bug Fixes

* **buddy:** ensure DCC Buddy triggers reliably across CUA CLI, Host, and MCP ([#520](https://github.com/dcc-mcp/dcc-cua/issues/520)) ([e620e36](https://github.com/dcc-mcp/dcc-cua/commit/e620e369923eeade281db7ecebfbf387994abad7))
* **extension,cli:** harden paired form automation, deferred reload, and store preflight pin ([#534](https://github.com/dcc-mcp/dcc-cua/issues/534)) ([c8431aa](https://github.com/dcc-mcp/dcc-cua/commit/c8431aa80957939614304a3c2fb5f40b251b34d1))
* recover optional companion feedback across reconnects ([#533](https://github.com/dcc-mcp/dcc-cua/issues/533)) ([e2fcf16](https://github.com/dcc-mcp/dcc-cua/commit/e2fcf16ecc06236056cfe1bd47176dbaa856bf10))
* **windows-uia:** make credential policy classification role-aware for non-secret controls ([#545](https://github.com/dcc-mcp/dcc-cua/issues/545)) ([f553573](https://github.com/dcc-mcp/dcc-cua/commit/f5535739b781185c444656d1dd2cf7a9d6e66c9f))
* **windows-uia:** support TabItem SelectionItemPattern click, [#32770](https://github.com/dcc-mcp/dcc-cua/issues/32770) role/readback, and bump cua-driver 0.74.1 ([#542](https://github.com/dcc-mcp/dcc-cua/issues/542)) ([6af8748](https://github.com/dcc-mcp/dcc-cua/commit/6af874870d2fc4949c61878f6970e10100b47438))

## [1.25.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.24.0...v1.25.0) (2026-12-08)


### Features

* **browser:** cross-platform semantic tab groups and design doc ([#512](https://github.com/dcc-mcp/dcc-cua/issues/512)) ([#514](https://github.com/dcc-mcp/dcc-cua/issues/514)) ([4c29255](https://github.com/dcc-mcp/dcc-cua/commit/4c29255be45d71546036a41f32343e996da94d8a))
* **buddy:** exempt click-through DCC.Buddy.Overlay.v1 in visible_desktop_proof & refresh simplified CLI/ORAV docs ([#504](https://github.com/dcc-mcp/dcc-cua/issues/504)) ([b51d164](https://github.com/dcc-mcp/dcc-cua/commit/b51d16412fbb2a4daa164f75dbf05387cb877bdc))
* **buddy:** integrate dcc-buddy v0.2.0 status/YieldOverlay handoff and remove legacy in-process overlays ([#491](https://github.com/dcc-mcp/dcc-cua/issues/491)) ([e0babd4](https://github.com/dcc-mcp/dcc-cua/commit/e0babd411f24efe1ad67c658864ce0462f62d183))
* **cli:** add action-specific help for friendly window actions ([#503](https://github.com/dcc-mcp/dcc-cua/issues/503)) ([9245bf0](https://github.com/dcc-mcp/dcc-cua/commit/9245bf08c4a49145bbe75132866ed8cc29c436c6))
* **click:** return observation-pixel center and confidence on unsupported_action ([#496](https://github.com/dcc-mcp/dcc-cua/issues/496)) ([#516](https://github.com/dcc-mcp/dcc-cua/issues/516)) ([77e0e18](https://github.com/dcc-mcp/dcc-cua/commit/77e0e18cf523c454354b70319e674bc9fecff89b))
* **cli:** route MCP/task-jsonl and discovery commands to Resident Host on non-interactive desktops ([#477](https://github.com/dcc-mcp/dcc-cua/issues/477)) ([9aac3c4](https://github.com/dcc-mcp/dcc-cua/commit/9aac3c440c0ea5a4c82f82bf03ac5dcbb6b86843))
* **cli:** wire PolicyBackedConfirmationHost into host and mcp-server entrypoints ([#506](https://github.com/dcc-mcp/dcc-cua/issues/506)) ([49ce01f](https://github.com/dcc-mcp/dcc-cua/commit/49ce01f06f9170daea07eb4f8a3e4fb7350da166))
* **companion:** unify default Swarm Companion, DCC/creative VFX, soft-body dynamics, and data-driven FX extensibility ([#486](https://github.com/dcc-mcp/dcc-cua/issues/486)) ([7b5297e](https://github.com/dcc-mcp/dcc-cua/commit/7b5297ef2fc8908ea062a77bda11065938a06321))
* **core,host,cli:** report cross-window effects and target frame digest in action results ([#509](https://github.com/dcc-mcp/dcc-cua/issues/509)) ([ff0efaf](https://github.com/dcc-mcp/dcc-cua/commit/ff0efafd65509aa94050f36c6786e12cbb2ccd45))
* **cua:** add Outlook profile, bounded paced typing, and host CLI conveniences ([#489](https://github.com/dcc-mcp/dcc-cua/issues/489)) ([5dd81d4](https://github.com/dcc-mcp/dcc-cua/commit/5dd81d4d19de238b90775266570017c42a12cfa3))
* **cua:** optimize browser extension, add CDP provider, Qt/UE in-process probes, and Windows pipe client ([bccfc8b](https://github.com/dcc-mcp/dcc-cua/commit/bccfc8bdb342b8470d0478c17cbfa4cb855d21d3))
* **cua:** SASH observation compaction, Single-Flight conflict policy, action sequences, and live-observation dirty-frame cache ([#481](https://github.com/dcc-mcp/dcc-cua/issues/481)) ([dcc6103](https://github.com/dcc-mcp/dcc-cua/commit/dcc6103a155866e949aa00ce439e950435b1c83d))
* **cua:** semantic memory store and cheap-verify fast-path cache ([#513](https://github.com/dcc-mcp/dcc-cua/issues/513)) ([#515](https://github.com/dcc-mcp/dcc-cua/issues/515)) ([f7b55c8](https://github.com/dcc-mcp/dcc-cua/commit/f7b55c88d986cb3e3b20dc2107c0b2c558863a91))
* **cua:** upgrade CVSDK, Swarm Cursors companion architecture, and automated browser extension ([33b9105](https://github.com/dcc-mcp/dcc-cua/commit/33b910582c75a9555f1b84d7cc86a65cdc33bf25))
* expose model quality skill standalone ([2198872](https://github.com/dcc-mcp/dcc-cua/commit/219887272015fb7a0c2f5daaa701a5059ac9d2f3))
* expose model quality skill standalone ([3b909f4](https://github.com/dcc-mcp/dcc-cua/commit/3b909f4ff9a772154894678fa6f2e2c50f7c9c93))
* **indicator,browser:** refine swarm companion studio styling and de-clutter VFX ([#488](https://github.com/dcc-mcp/dcc-cua/issues/488)) ([8c86206](https://github.com/dcc-mcp/dcc-cua/commit/8c86206db8b6a123bccb99ba39c3f2f15048e817))
* **policy:** add user-configurable policy.json and PolicyBackedConfirmationHost ([#505](https://github.com/dcc-mcp/dcc-cua/issues/505)) ([c74dcc0](https://github.com/dcc-mcp/dcc-cua/commit/c74dcc088a14165f512bbbb4a5b894279d5e6f2c))
* **release:** package and self-update dcc-cua-uia.exe in Windows SKU ([#479](https://github.com/dcc-mcp/dcc-cua/issues/479)) ([eabf8bc](https://github.com/dcc-mcp/dcc-cua/commit/eabf8bc78760d7e089ad2323c921cdd21673d726))
* **release:** package C ABI SDK shared library and header in cross-platform SKUs ([#485](https://github.com/dcc-mcp/dcc-cua/issues/485)) ([0a98178](https://github.com/dcc-mcp/dcc-cua/commit/0a9817863173691039ac5396930089e22d5819ac))
* **sdk:** add thin in-process C ABI shared library crate (dcc-cua-sdk) ([#482](https://github.com/dcc-mcp/dcc-cua/issues/482)) ([c1f9793](https://github.com/dcc-mcp/dcc-cua/commit/c1f97935035a0d0658cd4e0ccb61b61eeb5c0e3c))
* **snapshot:** expose per-element bounds_observation and subtree mismatch checks ([#493](https://github.com/dcc-mcp/dcc-cua/issues/493)) ([#511](https://github.com/dcc-mcp/dcc-cua/issues/511)) ([42a9619](https://github.com/dcc-mcp/dcc-cua/commit/42a9619d32780fe5e23020d9daea5c9ce4bb81ee))
* **uia:** add ShellExecuteExW launcher, readiness probe, and CLI manifest exposure ([#480](https://github.com/dcc-mcp/dcc-cua/issues/480)) ([3c572fe](https://github.com/dcc-mcp/dcc-cua/commit/3c572fe06d1cf8104feacdc916359d7896ff1f98))
* **uia:** add Windows integrity probe, UIPI routing policy, and lazy worker supervisor ([#484](https://github.com/dcc-mcp/dcc-cua/issues/484)) ([9f7f38b](https://github.com/dcc-mcp/dcc-cua/commit/9f7f38b4f2c363a5d99715363024cbdd98499e6b))
* **uia:** split dedicated Windows UIAccess worker crate (dcc-cua-uia) ([#478](https://github.com/dcc-mcp/dcc-cua/issues/478)) ([60ca023](https://github.com/dcc-mcp/dcc-cua/commit/60ca023207038c5e99714206d31d6e4fa50240de))
* **windows-uia:** read back set-value and report set_value_noop on QML inputs ([#510](https://github.com/dcc-mcp/dcc-cua/issues/510)) ([751dce2](https://github.com/dcc-mcp/dcc-cua/commit/751dce25bdf7f7e0a8bc2d073d940c7323c19ebd))


### Bug Fixes

* align browser changes with layout checks ([c4cab05](https://github.com/dcc-mcp/dcc-cua/commit/c4cab0585deb1215128e22ecb7fcdf13931e51ad))
* align owned webview stale-state guard ([219e08a](https://github.com/dcc-mcp/dcc-cua/commit/219e08ad2b77b8d39c239d3546c5801f88a5b079))
* allow owned webview uia descendants ([3dabcd5](https://github.com/dcc-mcp/dcc-cua/commit/3dabcd5a5e1f41d98869daec0cbd2afcffa4d7e0))
* allow owned WebView2 UIA descendants ([#472](https://github.com/dcc-mcp/dcc-cua/issues/472)) ([f8e1548](https://github.com/dcc-mcp/dcc-cua/commit/f8e154812ed2494ad70530f413004fdbca634ce5))
* automate browser setup and restore release planning ([264dbdd](https://github.com/dcc-mcp/dcc-cua/commit/264dbddc5c291721e3f8acadadb81833c542ecaa))
* bound UV chart gap queries ([ec1b27a](https://github.com/dcc-mcp/dcc-cua/commit/ec1b27a092f5870288cacbcfb903bfaba74b6b2a))
* **browser-extension:** add bounded pixel-click fallback for Chrome ToolbarActionView auto-pair ([#507](https://github.com/dcc-mcp/dcc-cua/issues/507)) ([82f6c51](https://github.com/dcc-mcp/dcc-cua/commit/82f6c517f8e526d45f10d3ecad5cc88e7decbc73))
* budget cold Intel native release builds ([#527](https://github.com/dcc-mcp/dcc-cua/issues/527)) ([9d26136](https://github.com/dcc-mcp/dcc-cua/commit/9d261365b5fd93ad71146db8a32b192ecda6ec51))
* **clippy:** collapse nested if in cdp integration test ([d6cdd6a](https://github.com/dcc-mcp/dcc-cua/commit/d6cdd6a703dafa9389fbce5c36998eae068defd4))
* drain watcher cursor ownership before session cleanup ([#524](https://github.com/dcc-mcp/dcc-cua/issues/524)) ([e146221](https://github.com/dcc-mcp/dcc-cua/commit/e1462216a4c1d59279c24c63e82e123148cdae00))
* enforce owned WebView mutation guards ([944aac5](https://github.com/dcc-mcp/dcc-cua/commit/944aac57c24589b068d6c2d4d541b15c7e042eb4))
* gate releases on exact-source CI ([a4944c5](https://github.com/dcc-mcp/dcc-cua/commit/a4944c570384bc29fbfa41b58f9dc4cf3187379f))
* harden decision program recovery contract ([0135523](https://github.com/dcc-mcp/dcc-cua/commit/01355239a3d8c9d8bc305ec86cc50d648dfac136))
* harden model quality acceptance ([7b67297](https://github.com/dcc-mcp/dcc-cua/commit/7b6729714cb904709fc5fc2b7c40439d979547c4))
* harden model quality audit ([8c0feb3](https://github.com/dcc-mcp/dcc-cua/commit/8c0feb3a9d87da2a0bb87ab482775a3622b97cc8))
* offset batched chart gap queries ([4b429ef](https://github.com/dcc-mcp/dcc-cua/commit/4b429ef7c568832ecfa488abb3e3b89c8557d401))
* package general CUA decision helper ([fd8fd49](https://github.com/dcc-mcp/dcc-cua/commit/fd8fd49efcb5b7573c774d1e5aa1fee9a2055ef6))
* package general CUA decision helper ([b8aafa0](https://github.com/dcc-mcp/dcc-cua/commit/b8aafa0714c2b7d4241c00257947dee675f1b610))
* persist proofs before reconciliation blocks ([40ac116](https://github.com/dcc-mcp/dcc-cua/commit/40ac116a5f7c2d517ed83a9aeb64306df5e2542a))
* pin documented browser activation driver ([2314671](https://github.com/dcc-mcp/dcc-cua/commit/2314671f1630cbdd1b461ef1e84ba5733bd57c17))
* pin driver with CIM child cleanup ([a8ec499](https://github.com/dcc-mcp/dcc-cua/commit/a8ec499eb9b4c2f26e1683bb8f271781fbf04468))
* pin integrated browser driver ([549632a](https://github.com/dcc-mcp/dcc-cua/commit/549632ab67215ce9774f6ade8ba21ff68b2bc26e))
* pin verified driver contracts ([6cc8cc5](https://github.com/dcc-mcp/dcc-cua/commit/6cc8cc540e3fd23521f6c899ad21d900365c919a))
* preserve release checks and budget Intel CI ([#525](https://github.com/dcc-mcp/dcc-cua/issues/525)) ([dd059c7](https://github.com/dcc-mcp/dcc-cua/commit/dd059c76e26bea9269b67cb9628be8bcd76c733d))
* preserve settled batch proofs ([45e451a](https://github.com/dcc-mcp/dcc-cua/commit/45e451a39eb1d33e571957d4a730700312b1a997))
* publish extension updater checksums ([#528](https://github.com/dcc-mcp/dcc-cua/issues/528)) ([aefb109](https://github.com/dcc-mcp/dcc-cua/commit/aefb109d8eae2fd2316935c1bd7d05b4524f503b))
* refresh macOS input readiness ([b21b16c](https://github.com/dcc-mcp/dcc-cua/commit/b21b16cca0b9db211d3b56be8e8dd0aad97bc66b))
* retry CI job identity lookup ([4eb42d9](https://github.com/dcc-mcp/dcc-cua/commit/4eb42d94673707e65533540bacd7ef85406d0f6d))
* retry transient Blender activation ([a4b008f](https://github.com/dcc-mcp/dcc-cua/commit/a4b008fd42616db25dda2adbaabb0b2350261be3))
* use reviewed macOS toolchain in release builds ([#475](https://github.com/dcc-mcp/dcc-cua/issues/475)) ([82caf55](https://github.com/dcc-mcp/dcc-cua/commit/82caf551ec79b0f382caea539811a9988f34f279))
* verify browser tab activation ([6198a77](https://github.com/dcc-mcp/dcc-cua/commit/6198a77f3c5f0b39691f428aa0796001e7453156))
* verify browser tab foreground activation ([077e8ee](https://github.com/dcc-mcp/dcc-cua/commit/077e8ee0f4e2a805628832d486a4cba53105e52e))
* wait for Electron accessibility before GUI input ([#526](https://github.com/dcc-mcp/dcc-cua/issues/526)) ([20e6a3e](https://github.com/dcc-mcp/dcc-cua/commit/20e6a3e4b7d986ed8d965d585dbc0149437aa036))


### Performance Improvements

* measure and optimize browser tasks ([0db4c8a](https://github.com/dcc-mcp/dcc-cua/commit/0db4c8ab7b8533717ffa6eee03c1667df4ea0c63))

## [1.24.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.23.0...v1.24.0) (2026-12-01)


### Features

* add cross-DCC model quality skill ([5aac5d3](https://github.com/dcc-mcp/dcc-cua/commit/5aac5d3b6166797f22a080c1cce416ad83aa8e84))
* expand cross-DCC model quality acceptance ([4efa196](https://github.com/dcc-mcp/dcc-cua/commit/4efa19649181593fef8a6ba2d6c003a725a188d1))
* expand cross-DCC quality acceptance ([7b70e75](https://github.com/dcc-mcp/dcc-cua/commit/7b70e755b645784486db7c55c6ab7cba69ee2d0c))
* expose OBJ winding contract ([44ea0ad](https://github.com/dcc-mcp/dcc-cua/commit/44ea0ad41ccd090111826e27d75e9d072e5feea5))
* measure UV overlap at texture resolution ([23c5a02](https://github.com/dcc-mcp/dcc-cua/commit/23c5a0293c57308d8cfb62bff24b89ad93f384a0))
* package default CUA router ([#467](https://github.com/dcc-mcp/dcc-cua/issues/467)) ([2c42438](https://github.com/dcc-mcp/dcc-cua/commit/2c42438178ce78ee5326870415e3123990811f90))
* route complex CUA workflows ([9913d3e](https://github.com/dcc-mcp/dcc-cua/commit/9913d3e7039e0574091334a61bdee5f6dcf39cfb))
* route complex CUA workflows ([ccf8fbf](https://github.com/dcc-mcp/dcc-cua/commit/ccf8fbfb37733feed1d5939c00ab44fd61d2b75e))


### Bug Fixes

* audit orientation per mesh component ([d2c014a](https://github.com/dcc-mcp/dcc-cua/commit/d2c014a3728c780676ffebd1633046a3f037eb85))
* await cursor restoration before cleanup ([f72e56a](https://github.com/dcc-mcp/dcc-cua/commit/f72e56a46e7d0f9a0b07b801fcde2f27a25ff71d))
* clarify raw input capture serialization ([eed2eb3](https://github.com/dcc-mcp/dcc-cua/commit/eed2eb3ba655171e9308fa4cdf62673a4a42387b))
* declare model quality workflow metadata ([5a54f1f](https://github.com/dcc-mcp/dcc-cua/commit/5a54f1f5dd08d9e5991b6070ac7b9fdbd8ffcbd7))
* describe decision batch exhaustion ([fb3ba0f](https://github.com/dcc-mcp/dcc-cua/commit/fb3ba0ff28d5cc740405bea2c602c9a4a551ef65))
* distinguish cleared foreground in GUI E2E ([f7004a5](https://github.com/dcc-mcp/dcc-cua/commit/f7004a56b2e158addbedf8bfbc08352ef2607fe1))
* distinguish decision batch exhaustion ([793dc0a](https://github.com/dcc-mcp/dcc-cua/commit/793dc0a38fcc27f3e91d5a874e02c98ea1d4e6da))
* distinguish unavailable UV audit dependencies ([dfb9ed2](https://github.com/dcc-mcp/dcc-cua/commit/dfb9ed2b07069125abb30a15c85517d4c80d20df))
* document decision program boundaries ([402db47](https://github.com/dcc-mcp/dcc-cua/commit/402db47af3cda6def177172fc5815147b76b79c6))
* keep launch values out of doctor preflight ([886a25a](https://github.com/dcc-mcp/dcc-cua/commit/886a25a9099df014f9a49fd8c5fa06689a7cd2c7))
* match UV charts by coordinate ([1bab312](https://github.com/dcc-mcp/dcc-cua/commit/1bab31262736e036bf8c1ba910a2d7ff03dbebef))
* preserve launch option token boundaries ([c6cd341](https://github.com/dcc-mcp/dcc-cua/commit/c6cd3418ccf7cf67418f9e13298ddaf51d8f2eec))
* preserve Windows launch scene arguments ([53a4560](https://github.com/dcc-mcp/dcc-cua/commit/53a45603786eb8e05672e3482621170ff18a42ac))
* reject out-of-range UDIM rows ([99c993c](https://github.com/dcc-mcp/dcc-cua/commit/99c993cf90b199da0739eb59ad19cc401e2ef858))
* reuse CI runs for refreshed release PRs ([#468](https://github.com/dcc-mcp/dcc-cua/issues/468)) ([227e941](https://github.com/dcc-mcp/dcc-cua/commit/227e9412d37cf4e02149a1a331a19356bc9122ff))
* track cursor drift independently ([ef46f48](https://github.com/dcc-mcp/dcc-cua/commit/ef46f4850f54057a03cdabe686af81d0974654dd))
* use rstest for GUI foreground probe ([cba7272](https://github.com/dcc-mcp/dcc-cua/commit/cba7272efcb64b4459a1100ab8fcec0d777940ce))
* wait for Blender X11 manager readiness ([35251eb](https://github.com/dcc-mcp/dcc-cua/commit/35251eb190e4c2c6686d96364c42a4c71ce9713a))

## [1.23.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.22.0...v1.23.0) (2026-11-30)


### Features

* accelerate and measure guarded DCC workflows ([df2b4f9](https://github.com/dcc-mcp/dcc-cua/commit/df2b4f914ce752f9c0e02e4311bd6be408d8ec35))
* add adaptive native UI decision programs ([1a997c9](https://github.com/dcc-mcp/dcc-cua/commit/1a997c9ed067a938bad4e1be6160be397bbd0811))
* add Linux dual-display Blender agent benchmark ([867b995](https://github.com/dcc-mcp/dcc-cua/commit/867b995e5312a49666c665302cd200dd956e559d))
* expose CUA task tools to terminal scripts ([#455](https://github.com/dcc-mcp/dcc-cua/issues/455)) ([b639b30](https://github.com/dcc-mcp/dcc-cua/commit/b639b304459852a00c624257000c5866253008dc))
* project CLI and MCP image results on demand ([#453](https://github.com/dcc-mcp/dcc-cua/issues/453)) ([c554cab](https://github.com/dcc-mcp/dcc-cua/commit/c554cab2e0f61b2a626aa5a1579135344591a403))
* resume checkpointed Blender workflows ([#443](https://github.com/dcc-mcp/dcc-cua/issues/443)) ([8963c4d](https://github.com/dcc-mcp/dcc-cua/commit/8963c4dc963c4533d261ef76f41001ae9a91e6a4))
* support signed decimal modeling inputs ([#447](https://github.com/dcc-mcp/dcc-cua/issues/447)) ([1f5da3a](https://github.com/dcc-mcp/dcc-cua/commit/1f5da3a55440e74b4669b0d612c437cd1ebd8982))
* verify hard-surface modeling techniques on a shared fixture ([#445](https://github.com/dcc-mcp/dcc-cua/issues/445)) ([4e676cb](https://github.com/dcc-mcp/dcc-cua/commit/4e676cb1c606fe680f769f6f3fb262eec7afc5f6))


### Bug Fixes

* accept bounded GTK descendant X11 focus ([cbe10d8](https://github.com/dcc-mcp/dcc-cua/commit/cbe10d8e5c37b2d5c4d35b9cb0bf9b0ae145ae99))
* allow busy DCC windows to acknowledge activation ([#442](https://github.com/dcc-mcp/dcc-cua/issues/442)) ([0f8f8fa](https://github.com/dcc-mcp/dcc-cua/commit/0f8f8fa1acb81f31e4abec90551fda03ba4322bc))
* allow cross-screen pointer return and recheck chord keys ([7767a36](https://github.com/dcc-mcp/dcc-cua/commit/7767a3628a1370ab62f842f80f486d8f991dcf4c))
* **ci:** retry delayed artifact visibility ([ee86885](https://github.com/dcc-mcp/dcc-cua/commit/ee868858107b05d59729fcdb1bb29a2cc8b45e90))
* **cli:** validate task actions and banner startup ([8b8b5cf](https://github.com/dcc-mcp/dcc-cua/commit/8b8b5cfc141d80298a4fa7da8af16f47dc536bca))
* deliver X11 input to exact focused child ([#452](https://github.com/dcc-mcp/dcc-cua/issues/452)) ([1df2707](https://github.com/dcc-mcp/dcc-cua/commit/1df2707ddfb531c2a08c75b1e009e3980cbfdbf1))
* diagnose Windows activation probes ([5fb5086](https://github.com/dcc-mcp/dcc-cua/commit/5fb50866802abeaa157c077981e8394de9ac3e65))
* distinguish X11 grab transitions from focus loss ([5be86c0](https://github.com/dcc-mcp/dcc-cua/commit/5be86c0019a2ede12ffd6d6a50af55a2f749c7f5))
* enforce Qt readiness and harden task startup ([480d657](https://github.com/dcc-mcp/dcc-cua/commit/480d657be0bd3e5444dcf7c03ea90f161da8401a))
* fence X11 focus reads and check pointer before movement ([f787c42](https://github.com/dcc-mcp/dcc-cua/commit/f787c4251e0803cb8dd30c772595f5608f6c7204))
* harden guarded X11 focus and dispatch checks ([a710471](https://github.com/dcc-mcp/dcc-cua/commit/a7104714d43f6979cd8e7404cbc0d238560d2c62))
* **indicator:** keep startup diagnostics within layout limit ([0ea4649](https://github.com/dcc-mcp/dcc-cua/commit/0ea46496ec30652af2b632ced2ea89a8ed792839))
* journal mixed program batches atomically ([#457](https://github.com/dcc-mcp/dcc-cua/issues/457)) ([d54db1b](https://github.com/dcc-mcp/dcc-cua/commit/d54db1bed5837c6926cf7b80e0d83bce8ac7724e))
* narrow X11 observation fences and verify receiver selection ([60ceee4](https://github.com/dcc-mcp/dcc-cua/commit/60ceee49d001dfd598a2bc8f041bfdd11412071e))
* preserve X11 interruption and capture deadlines ([84d3e66](https://github.com/dcc-mcp/dcc-cua/commit/84d3e666b326aeb4f50d95506bdac4beed6c0d94))
* propagate X11 fence release errors ([44e62b1](https://github.com/dcc-mcp/dcc-cua/commit/44e62b11adcf064a734152c6eeeae7cd183cab39))
* read complete Xvfb display number line ([b41954d](https://github.com/dcc-mcp/dcc-cua/commit/b41954d11fc47c7f2fc8a141c2f1716a8e5f8e41))
* redact credential values in UIA snapshots ([73545e8](https://github.com/dcc-mcp/dcc-cua/commit/73545e8dc400fd55d0899bb7893af6113877a36a))
* refresh X11 key map at every pointer sample ([6afb0ef](https://github.com/dcc-mcp/dcc-cua/commit/6afb0ef27dd18c8766eae1e1661b04859844a7a8))
* retain focus lifecycle through guarded X11 actions ([67353e8](https://github.com/dcc-mcp/dcc-cua/commit/67353e84673ad899cc87e6e4fc78bc71dfb2a49a))
* retain X11 focus evidence and recheck keyboard state ([6ec733e](https://github.com/dcc-mcp/dcc-cua/commit/6ec733e999a5a04a914a75778d00b1d27876d713))
* **sdk:** adopt Try CUA Driver 0.60.0 ([8bd6fe9](https://github.com/dcc-mcp/dcc-cua/commit/8bd6fe93061ac751072599caedd9eddb9a3f740d))
* stop X11 drags when a Lock key is held ([1209286](https://github.com/dcc-mcp/dcc-cua/commit/12092867015eee0dc7a68d74b0ad8b327d93ed0a))
* track guarded X11 focus receiver lifecycle ([eed0355](https://github.com/dcc-mcp/dcc-cua/commit/eed0355354b228cea16ed45061743f6a666ecfc7))


### Performance Improvements

* cache Windows UIA snapshot properties ([daab00a](https://github.com/dcc-mcp/dcc-cua/commit/daab00a6a5ad82f91ec5966fe4fa980ec4311e2a))
* cache Windows UIA snapshot properties ([daab00a](https://github.com/dcc-mcp/dcc-cua/commit/daab00a6a5ad82f91ec5966fe4fa980ec4311e2a))
* cache Windows UIA snapshot properties ([b058e39](https://github.com/dcc-mcp/dcc-cua/commit/b058e39c56ec3744a697cdd0679cd6c78a6ebfd4))
* reuse final observations between window plans ([#441](https://github.com/dcc-mcp/dcc-cua/issues/441)) ([b374d75](https://github.com/dcc-mcp/dcc-cua/commit/b374d7535df9379b81938911c36f4853da2a4ec9))

## [1.22.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.21.0...v1.22.0) (2026-11-24)


### Features

* **profiles:** fence versioned DCC runtime matching ([e0a48e0](https://github.com/dcc-mcp/dcc-cua/commit/e0a48e05d7da81f7ee323301490d01bbc9846c96))

## [1.21.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.20.1...v1.21.0) (2026-11-23)


### Features

* add versioned 3ds Max semantic profiles ([5331520](https://github.com/dcc-mcp/dcc-cua/commit/533152007f1265adce216d261f2d81298e2bc538))
* **profiles:** cover Blender Houdini and Nuke ([c831115](https://github.com/dcc-mcp/dcc-cua/commit/c83111515468982c9f8469fd852d513e2fa4c1f9))

## [1.20.1](https://github.com/dcc-mcp/dcc-cua/compare/v1.20.0...v1.20.1) (2026-11-23)


### Bug Fixes

* address CodeRabbit occlusion feedback ([a343c6c](https://github.com/dcc-mcp/dcc-cua/commit/a343c6cdfd0f0eb8c9824b276022f0ef8b37ad96))
* group exact capture request data ([0a361e0](https://github.com/dcc-mcp/dcc-cua/commit/0a361e00de18e57238dd03c97f94a1a0cc1a855f))
* preserve exact capture boundary semantics ([bc00e5f](https://github.com/dcc-mcp/dcc-cua/commit/bc00e5fa850c63670dddb3f9405094ed2a3827cb))
* preserve occluded window automation ([94b2729](https://github.com/dcc-mcp/dcc-cua/commit/94b2729b82095cfea7a1489611e0d52b5bafbc74))
* satisfy latest clippy capture checks ([5416177](https://github.com/dcc-mcp/dcc-cua/commit/5416177fe49f8d9126cd8c8e81bc212e3dd4ca01))
* satisfy rust layout policy ([c4400d6](https://github.com/dcc-mcp/dcc-cua/commit/c4400d63bb9a3dd061e26a00bef3ef75b759bbf2))

## [1.20.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.19.5...v1.20.0) (2026-11-20)


### Features

* **capture:** define bounded frame quality evidence ([547b8bd](https://github.com/dcc-mcp/dcc-cua/commit/547b8bdb381df66102bb79265596b7309dd72a57))
* define bounded frame quality evidence ([73fceb7](https://github.com/dcc-mcp/dcc-cua/commit/73fceb7270b817588c7b068daf219fa03d60c781))


### Bug Fixes

* **browser:** inspect native consent within existing agent authority ([53a393d](https://github.com/dcc-mcp/dcc-cua/commit/53a393d0386f00df06a8341de568556aabdaaedb))
* **browser:** pin native consent bubble classification ([98600d6](https://github.com/dcc-mcp/dcc-cua/commit/98600d6bd917d824c7f2c2e0d0da73688a139f07))
* **browser:** prefer exact owned consent inspection ([9fe0540](https://github.com/dcc-mcp/dcc-cua/commit/9fe05408b010ff5d2ac72419d5a8131feac695cb))
* **browser:** preserve consent classification across task preparation ([3b1ae94](https://github.com/dcc-mcp/dcc-cua/commit/3b1ae945b41fb380c2dc34b2a03d7cde013e2e39))
* preserve SDK screenshot failure diagnostics ([e1a83ec](https://github.com/dcc-mcp/dcc-cua/commit/e1a83ec93b25e5ceab7f3484e957c94d9d275295))

## [1.19.5](https://github.com/dcc-mcp/dcc-cua/compare/v1.19.4...v1.19.5) (2026-11-17)


### Bug Fixes

* **ci:** budget cold Intel verification within its job deadline ([4aa4684](https://github.com/dcc-mcp/dcc-cua/commit/4aa46848897479e81e2ee27fef069764ef2c9cfa))
* **ci:** preserve verification check names with matrix budgets ([c382543](https://github.com/dcc-mcp/dcc-cua/commit/c382543f9c931ddab8b16a846280d041e3db8456))
* **ci:** report bounded artifact inventory refusal reasons ([c1a22d4](https://github.com/dcc-mcp/dcc-cua/commit/c1a22d40030880f7d792a7ed94457d14576b94ec))
* **ci:** report bounded artifact inventory refusal reasons ([#417](https://github.com/dcc-mcp/dcc-cua/issues/417)) ([1d81396](https://github.com/dcc-mcp/dcc-cua/commit/1d81396f9da52d4bbc2b7c1a1414773ad7bfa0a5))
* **input:** keep foreground clicks in physical coordinates ([38a1d4f](https://github.com/dcc-mcp/dcc-cua/commit/38a1d4faeacde9b27f231f333b44d95fddc7449d))
* **input:** keep foreground clicks in physical coordinates ([#419](https://github.com/dcc-mcp/dcc-cua/issues/419)) ([38a1d4f](https://github.com/dcc-mcp/dcc-cua/commit/38a1d4faeacde9b27f231f333b44d95fddc7449d))
* **input:** report focus attempts from the dispatch count ([8c07c15](https://github.com/dcc-mcp/dcc-cua/commit/8c07c15bd9bb31e94bd8609da10d772cf0ced072))
* preserve physical coordinates for foreground input ([f1a482c](https://github.com/dcc-mcp/dcc-cua/commit/f1a482c567ad39b7adcc4758190b4e04fd3166bf))

## [1.19.4](https://github.com/dcc-mcp/dcc-cua/compare/v1.19.3...v1.19.4) (2026-11-16)


### Bug Fixes

* preserve browser setup delivery and identify the controlling agent ([3c63d08](https://github.com/dcc-mcp/dcc-cua/commit/3c63d08f89cd4a5bc0ff1c31cd6330ad4e1286d6))

## [1.19.3](https://github.com/dcc-mcp/dcc-cua/compare/v1.19.2...v1.19.3) (2026-11-13)


### Bug Fixes

* **ci:** preserve signal failures in Intel diagnostics ([90c4878](https://github.com/dcc-mcp/dcc-cua/commit/90c4878ee4124feffca15da94985f42032a9506d))
* **deps:** integrate Driver 0.49.1 compatibility source ([#401](https://github.com/dcc-mcp/dcc-cua/issues/401)) ([3d90b96](https://github.com/dcc-mcp/dcc-cua/commit/3d90b96266fe2368e3b2a94c89edf5bf3e625de3))
* retain Intel CI diagnostics within the job deadline ([5473b44](https://github.com/dcc-mcp/dcc-cua/commit/5473b4441fb6f4584d33d4680b36165fdd7f62f9))

## [1.19.2](https://github.com/dcc-mcp/dcc-cua/compare/v1.19.1...v1.19.2) (2026-11-13)


### Bug Fixes

* **ci:** attest exact artifact reads before bounded 404 retries ([72fd8b5](https://github.com/dcc-mcp/dcc-cua/commit/72fd8b5e3d1aadc5a07400e6275defea3b98b925))
* **core:** preserve unknown window discovery outcomes ([90ce9e3](https://github.com/dcc-mcp/dcc-cua/commit/90ce9e367f7ebb6cb885e9e6abf6b50de808fa2c))
* integrate verified artifact reader into window discovery CI ([e6ceb5e](https://github.com/dcc-mcp/dcc-cua/commit/e6ceb5ea6fccfaad3e98e8bcbfb64f9d8f9d11db))
* merge current main into window discovery candidate ([de00ca1](https://github.com/dcc-mcp/dcc-cua/commit/de00ca12184bb5798064e8249c52c5cb75583330))
* preserve owned browser startup failures and cleanup ([#402](https://github.com/dcc-mcp/dcc-cua/issues/402)) ([6594020](https://github.com/dcc-mcp/dcc-cua/commit/6594020c45b197c9d114fe1006af5357f27dab9a))
* **release:** skip refresh when main advances after checkout ([#404](https://github.com/dcc-mcp/dcc-cua/issues/404)) ([92e975d](https://github.com/dcc-mcp/dcc-cua/commit/92e975df355ded3dd6974a66f4a9aa7656932ad7))

## [1.19.1](https://github.com/dcc-mcp/dcc-cua/compare/v1.19.0...v1.19.1) (2026-11-11)


### Bug Fixes

* **cli:** guide recovery for unknown command completion ([9986a55](https://github.com/dcc-mcp/dcc-cua/commit/9986a55ac36016b5e207a6db8565c84d7edb8fc1))

## [1.19.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.18.0...v1.19.0) (2026-11-08)


### Features

* **host:** add opt-in request phase timing ([dd23e0d](https://github.com/dcc-mcp/dcc-cua/commit/dd23e0dc3de8edab9c2354cf5d4db5393a7d0313))

## [1.18.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.17.0...v1.18.0) (2026-11-06)


### Features

* **host:** support trusted native task workflows ([49acf15](https://github.com/dcc-mcp/dcc-cua/commit/49acf1547fe30bf1025ada6be06c8c8015575fe7))


### Bug Fixes

* **host:** fence task capture producers through lease expiry ([6a6ea6d](https://github.com/dcc-mcp/dcc-cua/commit/6a6ea6dd819a5cf3300e640f4bac465b7c5bd91c))
* **workflows:** retain authority deadlines and validate before launch ([d3bdc9b](https://github.com/dcc-mcp/dcc-cua/commit/d3bdc9b51b5902b2353f36f87c7e17755a52e543))


### Performance Improvements

* **host:** move owned response payloads ([4c95fa6](https://github.com/dcc-mcp/dcc-cua/commit/4c95fa6f53d903ddb08c25a83a9cb140ddb7a964))

## [1.17.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.16.1...v1.17.0) (2026-10-30)


### Features

* **sdk:** adopt Driver 0.38.0 compatibility source ([a0235a8](https://github.com/dcc-mcp/dcc-cua/commit/a0235a860e8b40cc0335068499a54d79f6cb9ca1))


### Bug Fixes

* **sdk:** pin reviewed Driver 0.38 ownership fixes ([42650e2](https://github.com/dcc-mcp/dcc-cua/commit/42650e2c5be3bbb8d398d2e8977f8503cf29a3c5))

## [1.16.1](https://github.com/dcc-mcp/dcc-cua/compare/v1.16.0...v1.16.1) (2026-10-26)


### Bug Fixes

* clarify passive capture and background UIA routing ([1872d02](https://github.com/dcc-mcp/dcc-cua/commit/1872d0210ecf21db3ffad2c4c7cfa4c161d6de88))
* **cli:** distinguish MCP cleanup outcomes from transport closure ([7c7f6cf](https://github.com/dcc-mcp/dcc-cua/commit/7c7f6cfe329a0f93071de048b73155e84e670d2b))
* **cli:** record MCP cleanup outcomes independently of EOF ([382fb92](https://github.com/dcc-mcp/dcc-cua/commit/382fb9237c6e004219b976df0e83602d5d50db28))

## [1.16.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.15.0...v1.16.0) (2026-10-26)


### Features

* **extension:** add scoped same-origin tab navigation ([c106421](https://github.com/dcc-mcp/dcc-cua/commit/c1064212bb6b726ae9836837712b4345393edd24))


### Bug Fixes

* **extension:** retain providers after navigation preflight refusals ([b71aef0](https://github.com/dcc-mcp/dcc-cua/commit/b71aef0083aba08f2ab076453fc28991eaac42dd))

## [1.15.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.14.0...v1.15.0) (2026-10-24)


### Features

* **cli:** add context-only executor diagnostics ([d02a092](https://github.com/dcc-mcp/dcc-cua/commit/d02a0927d6624f0ddca955d603836fc22d3b316b))
* **cli:** add context-only executor diagnostics ([#378](https://github.com/dcc-mcp/dcc-cua/issues/378)) ([78b0654](https://github.com/dcc-mcp/dcc-cua/commit/78b0654e28fb70fb42c993194d9d8f25b5d840a4))


### Bug Fixes

* avoid cursor startup for native window discovery ([c264eba](https://github.com/dcc-mcp/dcc-cua/commit/c264ebab2d3ffb0e4cf6963de77cee493a8fa811))
* **cli:** retain task-owned Host completion evidence ([d1e9aae](https://github.com/dcc-mcp/dcc-cua/commit/d1e9aae1af26e5112dc51d884bc219e1cb94329e))
* **perf:** preserve failed latency probe receipts ([0e01dd1](https://github.com/dcc-mcp/dcc-cua/commit/0e01dd180dff0452f01d77e5ee1ab90d347799b1))
* **perf:** preserve failed latency probe receipts ([450971f](https://github.com/dcc-mcp/dcc-cua/commit/450971f68a4e7aae20a6a7d42a6b3e2c95cba437))

## [1.14.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.13.0...v1.14.0) (2026-10-23)


### Features

* add guarded exact pixel dragging ([41731f2](https://github.com/dcc-mcp/dcc-cua/commit/41731f2fb208139e67345cc519168a66b113f162))
* add native focused popup diagnostics ([f541237](https://github.com/dcc-mcp/dcc-cua/commit/f5412374d40d9993a141460ab51cbda90e77fbe3))
* expose bound native popup diagnostics ([1b79fd7](https://github.com/dcc-mcp/dcc-cua/commit/1b79fd757c7dccf8b54bccf3ecc59f56d95e33b9))
* guard observed capture popup keyboard input ([ebe9f93](https://github.com/dcc-mcp/dcc-cua/commit/ebe9f93aac6053ef8ee47938dc5f5e71ec165c3a))
* observe selected native capture popups for keyboard input ([edac0a9](https://github.com/dcc-mcp/dcc-cua/commit/edac0a977aab79b39ec4c2acd9376fb02d5a8cf6))
* support bounded drags and observed Nuke search popups ([#374](https://github.com/dcc-mcp/dcc-cua/issues/374)) ([d61ba68](https://github.com/dcc-mcp/dcc-cua/commit/d61ba68d850ad9925cc3a28b08b127d68da74af8))


### Bug Fixes

* accept proven capture release during completed checks ([c23654f](https://github.com/dcc-mcp/dcc-cua/commit/c23654f668b31592d8dcb6b51652e363fc6792b0))
* attest popup keyboard ceiling in started tasks ([e7b1432](https://github.com/dcc-mcp/dcc-cua/commit/e7b14329c15be64c072ef08d448c08db7f43b4fc))
* await asynchronous registered cursor suppression ([df8de9c](https://github.com/dcc-mcp/dcc-cua/commit/df8de9ca1ff27b665c58bdfa978f09ebb6eb13d2))
* await balanced popup keyboard closure ([9249c31](https://github.com/dcc-mcp/dcc-cua/commit/9249c31f7e5d7e0fd81389c712627e35ebad9b7d))
* exclude registered overlays throughout native input ([42d413c](https://github.com/dcc-mcp/dcc-cua/commit/42d413c99dc0892f5445c4c6faa387f48d1619e4))
* gate capture on cursor restoration acknowledgements ([ac9c60e](https://github.com/dcc-mcp/dcc-cua/commit/ac9c60e873c5534fd7646fbb86a110749445e8c3))
* hide presenter before confirming cursor exclusion ([791d63c](https://github.com/dcc-mcp/dcc-cua/commit/791d63ca71c083d4c1fc828a11413f352b565da2))
* preserve peer overlays during native input ([1d98ae3](https://github.com/dcc-mcp/dcc-cua/commit/1d98ae319b18bb32e3c9ed6a2ee2d833c9eb4efa))
* recognize completed popup focus return to the exact root ([401bab8](https://github.com/dcc-mcp/dcc-cua/commit/401bab875a08eea92c9d1e46bae74440ece6db07))
* recognize forward popup closure in final keyboard checks ([ff01c57](https://github.com/dcc-mcp/dcc-cua/commit/ff01c57de9dc052899f77e27115fb58c3cf94c26))
* retain native input refusal diagnostics ([64dec14](https://github.com/dcc-mcp/dcc-cua/commit/64dec14d93a6258cf5a8edd3f90a341bdb4ccc08))
* retain native popup input refusal diagnostics ([a81f93d](https://github.com/dcc-mcp/dcc-cua/commit/a81f93d4ede542f84891506a128dac3f74a1bf62))
* serialize registered cursor restoration acknowledgements ([9a688bd](https://github.com/dcc-mcp/dcc-cua/commit/9a688bd5568ab4e1683e1a6bf6bfc73e56843bff))
* settle already destroyed popup postchecks ([f43a55f](https://github.com/dcc-mcp/dcc-cua/commit/f43a55fbcfd58efec761ffeb2fb621fd840e3f3f))
* validate popup captures by native capture mode ([46476bb](https://github.com/dcc-mcp/dcc-cua/commit/46476bb2e69597b9f5f03a1c9ad7f2e248c0bb4d))
* validate popup geometry after completed keyboard input ([3cc71ff](https://github.com/dcc-mcp/dcc-cua/commit/3cc71ffc079a165e512e85ddfee17c0d9d77f039))

## [1.13.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.12.2...v1.13.0) (2026-10-22)


### Features

* **browser:** pin trusted download filename metadata ([cbbceb6](https://github.com/dcc-mcp/dcc-cua/commit/cbbceb6a06d2e153f02a0391f1536ce0b166638b))
* **browser:** preserve download names and recover owned setup tabs ([#371](https://github.com/dcc-mcp/dcc-cua/issues/371)) ([e1a449e](https://github.com/dcc-mcp/dcc-cua/commit/e1a449e56cf2ba36ff32a74cde81178fdd023757))
* **browser:** request completed download filename metadata ([b272e6d](https://github.com/dcc-mcp/dcc-cua/commit/b272e6df08656be6bd4d1639ce7ae7c08fa31843))


### Bug Fixes

* attest macOS provider births and bound socket paths ([7144094](https://github.com/dcc-mcp/dcc-cua/commit/714409465285a5a1bc9047c7cea3f80dd1653122))
* await provider readiness and reconnect cleanup ([89cb203](https://github.com/dcc-mcp/dcc-cua/commit/89cb2038037fe61351edbf85e27b6cf9e9b31f1b))
* **browser:** clean up owned Windows setup tabs ([5c1e6a1](https://github.com/dcc-mcp/dcc-cua/commit/5c1e6a1b3b6a5eb520c433dbb194c14793c3c344))
* **browser:** report manual existing-profile setup recovery ([d412d37](https://github.com/dcc-mcp/dcc-cua/commit/d412d374c51f738bd99dc2d9312a71323379cf78))
* **ci:** separate GUI compilation from runtime timeout ([e764be8](https://github.com/dcc-mcp/dcc-cua/commit/e764be87f694a2f69f1415461036087ef5b31979))
* declare host endpoint test dependency ([7c11700](https://github.com/dcc-mcp/dcc-cua/commit/7c11700cb53081790caad0ded0095d4bf6631ffe))
* **extension:** bind browser input to authorized tasks ([#365](https://github.com/dcc-mcp/dcc-cua/issues/365)) ([ef46bf3](https://github.com/dcc-mcp/dcc-cua/commit/ef46bf3fe66570b0012b2c211f968eb6ccd3d84a))
* integrate native macOS pairing identity ([7e166d7](https://github.com/dcc-mcp/dcc-cua/commit/7e166d7c3be7c7f2a505b0d0c430c3c31d0e9cc3))
* integrate native macOS pairing identity ([a73ac44](https://github.com/dcc-mcp/dcc-cua/commit/a73ac44ba12d4141025989ba48d2eff2b5892bb6))
* integrate provider startup and disconnect cleanup ([6b95e3d](https://github.com/dcc-mcp/dcc-cua/commit/6b95e3ddb861be087cf7fb9368e452d7cb8106ed))
* integrate provider startup and disconnect cleanup ([0aa44d2](https://github.com/dcc-mcp/dcc-cua/commit/0aa44d2dd436229dd014bb80f89d3312abcdc9c4))
* reconcile Driver SDK upgrade with main ([d5242f5](https://github.com/dcc-mcp/dcc-cua/commit/d5242f5b13f8db1820387512e8acbe819f8acfef))
* update Driver SDK to 0.36.0 ([#356](https://github.com/dcc-mcp/dcc-cua/issues/356)) ([a9b3af1](https://github.com/dcc-mcp/dcc-cua/commit/a9b3af1f36c990ea25b9079d00356d055ed44fb2))

## [1.12.2](https://github.com/dcc-mcp/dcc-cua/compare/v1.12.1...v1.12.2) (2026-10-21)


### Bug Fixes

* align capture boundary tests and recovery scopes ([e90beb4](https://github.com/dcc-mcp/dcc-cua/commit/e90beb461d5a3e150a65f30ce6ab393bc0667403))
* focus exact native windows within guarded input attachments ([065ea57](https://github.com/dcc-mcp/dcc-cua/commit/065ea57b0315b169df16ad23811f6907473d391e))
* integrate current capture behavior with foreground recovery ([4e68994](https://github.com/dcc-mcp/dcc-cua/commit/4e68994fca668bb5a0da50239debe6dac644339e))
* preserve activation frames in physical DPI coordinates ([709aa88](https://github.com/dcc-mcp/dcc-cua/commit/709aa880fdd5fcb0d037aa95c61e4898820676f6))
* recover explicit foreground activation with a fenced UIA root ([fa5bc8c](https://github.com/dcc-mcp/dcc-cua/commit/fa5bc8cccd05d9fdc6e0a7a31849efb82b8686d5))
* recover Windows activation and empty occluders ([b81808b](https://github.com/dcc-mcp/dcc-cua/commit/b81808be09b6520d72ad82a6d6539af345abfd14))
* recover Windows foreground and physical-frame validation ([#366](https://github.com/dcc-mcp/dcc-cua/issues/366)) ([52237c9](https://github.com/dcc-mcp/dcc-cua/commit/52237c9720a14a45036e817f5e882feaf76be705))
* reduce pixel snapshot encoding and guide window recovery ([4c70a65](https://github.com/dcc-mcp/dcc-cua/commit/4c70a65a079f84b1551a418b8e01b978611e3b34))
* reduce pixel snapshot encoding and guide window recovery ([54fe50b](https://github.com/dcc-mcp/dcc-cua/commit/54fe50b90c71fa2693b94083f64db1b393042ffe))
* separate pixel observation and input recovery ([9c10a71](https://github.com/dcc-mcp/dcc-cua/commit/9c10a71a99a67b22ed256375bf1ff35fa41dbb88))
* separate pixel observation and input recovery ([9c10a71](https://github.com/dcc-mcp/dcc-cua/commit/9c10a71a99a67b22ed256375bf1ff35fa41dbb88))
* separate pixel observation and input recovery ([5583b1f](https://github.com/dcc-mcp/dcc-cua/commit/5583b1fce6208e4db4520de2f110d39d4b6f590c))

## [1.12.1](https://github.com/dcc-mcp/dcc-cua/compare/v1.12.0...v1.12.1) (2026-10-21)


### Bug Fixes

* admit read-only extension task diagnostics ([#360](https://github.com/dcc-mcp/dcc-cua/issues/360)) ([4f8613f](https://github.com/dcc-mcp/dcc-cua/commit/4f8613f184b998c9a61f03f6876047e9ba43181b))

## [1.12.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.11.2...v1.12.0) (2026-10-19)


### Features

* **browser:** enrich browser_download completion with proven artifact metadata ([8efbb7a](https://github.com/dcc-mcp/dcc-cua/commit/8efbb7a688bafebb02b5eae33538a24efe8b0337))
* **browser:** enrich browser_download completion with proven artifact metadata ([7831d89](https://github.com/dcc-mcp/dcc-cua/commit/7831d8987b2d09da1e8bca91a322e3d20be7716a))


### Bug Fixes

* **browser:** offload download enrichment off the async executor ([4849803](https://github.com/dcc-mcp/dcc-cua/commit/4849803e19f0989afbf7d428f208f4b0bfccd496))

## [1.11.2](https://github.com/dcc-mcp/dcc-cua/compare/v1.11.1...v1.11.2) (2026-10-18)


### Bug Fixes

* **browser:** keep prepare continuation on the public task bridge ([442bc3a](https://github.com/dcc-mcp/dcc-cua/commit/442bc3ad0c8303062f46e4cc6500a758d0fd8184))
* clarify connection-scoped task and observation lifetimes ([8c5a961](https://github.com/dcc-mcp/dcc-cua/commit/8c5a9611bc66fde701c7235b3b0d8d25bd37ad39))
* explain connection-scoped task and observation lifetimes ([e4d5df9](https://github.com/dcc-mcp/dcc-cua/commit/e4d5df9014acee3111e4311a12b95f442f0472c3))
* make lifetime recovery guidance executable ([58601f4](https://github.com/dcc-mcp/dcc-cua/commit/58601f4b022a62a0d6141435c6a878a062067494))
* **release:** authenticate Latest metadata requests ([8268f9c](https://github.com/dcc-mcp/dcc-cua/commit/8268f9caed86f29026fcf8820872e6bd9cd5242a))
* **release:** authenticate Latest metadata requests ([42257f3](https://github.com/dcc-mcp/dcc-cua/commit/42257f3b069316aac4a6d7b73fe37a4f5b62add4))
* **release:** bind draft sources before read-only builds ([b0038fc](https://github.com/dcc-mcp/dcc-cua/commit/b0038fc1d1be182e6a0f6dd7a596d9cb844cddce))
* **release:** bind resume to original uploaded asset identities ([a50c01f](https://github.com/dcc-mcp/dcc-cua/commit/a50c01fed580e216a693d7becf32264c70975be0))
* **release:** read draft publication metadata by release ID ([e5312fc](https://github.com/dcc-mcp/dcc-cua/commit/e5312fc8512c988746bc0fde7df6a07076fc7af0))
* **release:** read original build logs with terminal escapes ([e5defa0](https://github.com/dcc-mcp/dcc-cua/commit/e5defa04fc18bb523b15a749de242eb5be7db344))
* **release:** read original build logs with terminal escapes ([072e065](https://github.com/dcc-mcp/dcc-cua/commit/072e065ab844c51c2833f2cc543be400766a715c))
* **release:** resolve draft metadata by release identity ([92b3065](https://github.com/dcc-mcp/dcc-cua/commit/92b3065a2bb7803798803e714be519fcdbe6ce61))
* **release:** resolve draft source bindings before read-only builds ([817bbc9](https://github.com/dcc-mcp/dcc-cua/commit/817bbc952ab198f3290cabde183b7061b65d636f))
* **release:** resume from verified public prerelease staging ([d3bd6c8](https://github.com/dcc-mcp/dcc-cua/commit/d3bd6c89609f9933e029d2e7117073cf13945fb4))
* **release:** resume publication from verified native artifacts ([6c3e0ff](https://github.com/dcc-mcp/dcc-cua/commit/6c3e0ffbeee32730077a6dd85506eaaceadc4f97))
* **release:** resume publication from verified native artifacts ([65f3b1d](https://github.com/dcc-mcp/dcc-cua/commit/65f3b1d54e840cd704a2d2c9e0f34145701267d4))

## [1.11.1](https://github.com/dcc-mcp/dcc-cua/compare/v1.11.0...v1.11.1) (2026-10-18)


### Bug Fixes

* **cli:** distinguish absent resident hosts from other transport failures ([e4e4eae](https://github.com/dcc-mcp/dcc-cua/commit/e4e4eaec237ab1feae37552f59bb690d26c1bc15))
* **cli:** explain when the resident Host is not running ([6951545](https://github.com/dcc-mcp/dcc-cua/commit/6951545255de82da80a043d00e872cb04c38d1f2))
* preserve occlusion diagnostics and verify partial native capture ([6cc7cce](https://github.com/dcc-mcp/dcc-cua/commit/6cc7cce001289c7ea5b308e3b3cddb8badf7bf42))
* remove redundant unsafe capture proof block ([f099a5d](https://github.com/dcc-mcp/dcc-cua/commit/f099a5dd4a88851f27ba3ac5a9a7fb2ceda27bf7))
* retain scoped pixel observations under partial occlusion ([b6b05b4](https://github.com/dcc-mcp/dcc-cua/commit/b6b05b4c0aa3667052992a29590c8f198b1ffb08))
* retain scoped pixel observations under partial occlusion ([61c65ba](https://github.com/dcc-mcp/dcc-cua/commit/61c65ba0f4bd7e6083dd7229441f565acc04a1e4))

## [1.11.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.10.1...v1.11.0) (2026-10-17)


### Features

* add read-only local doctor context ([fdbf2bc](https://github.com/dcc-mcp/dcc-cua/commit/fdbf2bcad32a77a696d86cc2b1184f3420522b94))
* add read-only local doctor diagnostics ([9b25773](https://github.com/dcc-mcp/dcc-cua/commit/9b25773d731602779e90958ae5b0e5246aeb6ba3))
* integrate exact-window capture and single executable delivery ([#330](https://github.com/dcc-mcp/dcc-cua/issues/330)) ([7a3bc05](https://github.com/dcc-mcp/dcc-cua/commit/7a3bc05d135f90ecd892924b941a6525aadbddc9))


### Bug Fixes

* **cli:** preserve menu and diagnostics manifest contracts ([3168406](https://github.com/dcc-mcp/dcc-cua/commit/31684062329af7442c9c2c3e8441ef14451c2d3e))
* **host:** discard prepared pixels after authority ends ([d7a5507](https://github.com/dcc-mcp/dcc-cua/commit/d7a55079e4c0f66a557a9597834443e8b085ed35))
* **host:** drain every session with ended task authority ([301f2c0](https://github.com/dcc-mcp/dcc-cua/commit/301f2c08bd20b1caa88f2a6fab7493641d199772))
* **host:** preserve task authorization errors after cleanup ([89ff00e](https://github.com/dcc-mcp/dcc-cua/commit/89ff00e48e2eef24459777e9cfb732a9d4d2cd58))
* **host:** stop preparation when task authority ends ([0307fda](https://github.com/dcc-mcp/dcc-cua/commit/0307fdab395fd79c7aed77dcd6afb961fe1192db))
* initialize Windows cursor info size ([13686ee](https://github.com/dcc-mcp/dcc-cua/commit/13686ee78b00ff45439ff6c2ef02476b00558592))
* initialize Windows cursor info size ([1d3c93f](https://github.com/dcc-mcp/dcc-cua/commit/1d3c93f057761f39ffe92caba296713c69636c75))
* **release:** verify single executable install manifests ([56200f2](https://github.com/dcc-mcp/dcc-cua/commit/56200f2d45348421b01517f3c8006b2fcf65ed51))
* restore maximized windows before frame changes ([d2e8665](https://github.com/dcc-mcp/dcc-cua/commit/d2e86654481ab78c2bba2ba0ee16d5c2fba5c426))
* restore maximized windows before frame changes ([b9d0e09](https://github.com/dcc-mcp/dcc-cua/commit/b9d0e09dd21555fb24231ac985c7f080835d9671))
* suppress only owned indicators during pixel input ([ff5b548](https://github.com/dcc-mcp/dcc-cua/commit/ff5b548538c5d4f5ac17a36480c053d257f2a9c5))
* suppress only owned indicators during pixel input ([1c02661](https://github.com/dcc-mcp/dcc-cua/commit/1c02661d3935df0df063d33190274b2f8f35c207))
* **windows:** dismiss exact native popup menus safely ([7c927ad](https://github.com/dcc-mcp/dcc-cua/commit/7c927ad7154442322f8744dddbbba0db0c07ca9d))
* **windows:** dismiss exact native popup menus safely ([1510e1d](https://github.com/dcc-mcp/dcc-cua/commit/1510e1da62f53cd0e4aa521ab4337524c867b550))
* **windows:** harden native menu cancellation readback ([c7097a4](https://github.com/dcc-mcp/dcc-cua/commit/c7097a42f92e7eb8f01c4b7a18fd266c195308e2))

## [1.10.1](https://github.com/dcc-mcp/dcc-cua/compare/v1.10.0...v1.10.1) (2026-10-16)


### Bug Fixes

* **client:** diagnose unsupported URL endpoints before local IPC ([ed0c0d6](https://github.com/dcc-mcp/dcc-cua/commit/ed0c0d62a124f988939ef498af6d6b6e05e5b24b))
* **release:** require packaged background entry in install manifests ([0ad9790](https://github.com/dcc-mcp/dcc-cua/commit/0ad9790c7a10ce2592f14a253ab1bbc8a4415a11))

## [1.10.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.9.4...v1.10.0) (2026-10-13)


### Features

* expose read-only MCP connection diagnostics ([#312](https://github.com/dcc-mcp/dcc-cua/issues/312)) ([5891425](https://github.com/dcc-mcp/dcc-cua/commit/5891425515dff637d1a21ecad3a8bfcd02cf42de))


### Bug Fixes

* **cli:** add console-free MCP entry point ([#316](https://github.com/dcc-mcp/dcc-cua/issues/316)) ([4bde8f0](https://github.com/dcc-mcp/dcc-cua/commit/4bde8f072ba94c9ec7cf5f33d5bd3e81aab9c0a7))
* **cli:** preserve safe host supervisor errors ([#310](https://github.com/dcc-mcp/dcc-cua/issues/310)) ([8926d5c](https://github.com/dcc-mcp/dcc-cua/commit/8926d5c9fdfe041ee8b4f290b3115613e9c9060e))
* preserve semantic snapshots with cached UIA context ([#318](https://github.com/dcc-mcp/dcc-cua/issues/318)) ([50ac30d](https://github.com/dcc-mcp/dcc-cua/commit/50ac30d8b6aa6a8e13c79641400d17b57d485f61))

## [1.9.4](https://github.com/dcc-mcp/dcc-cua/compare/v1.9.3...v1.9.4) (2026-10-04)


### Bug Fixes

* **core:** preserve Windows desktop execution context in diagnostics ([#308](https://github.com/dcc-mcp/dcc-cua/issues/308)) ([b2a5a14](https://github.com/dcc-mcp/dcc-cua/commit/b2a5a147802ece095d7ba9c2ed1b8aad88186c97))

## [1.9.3](https://github.com/dcc-mcp/dcc-cua/compare/v1.9.2...v1.9.3) (2026-10-03)


### Bug Fixes

* expose scoped window restore in MCP tasks ([#306](https://github.com/dcc-mcp/dcc-cua/issues/306)) ([e36b49e](https://github.com/dcc-mcp/dcc-cua/commit/e36b49eafce12ea7dfa475fa6a1b6af4ebdd77a8))

## [1.9.2](https://github.com/dcc-mcp/dcc-cua/compare/v1.9.1...v1.9.2) (2026-09-26)


### Bug Fixes

* clarify isolated browser startup failures ([42ee098](https://github.com/dcc-mcp/dcc-cua/commit/42ee098973dda965df29e3db9305ef587b9267a2))
* narrow browser startup diagnostic wording ([557e0e8](https://github.com/dcc-mcp/dcc-cua/commit/557e0e8f22ce7dc351a186733bb7b6d1fc9e9d51))

## [1.9.1](https://github.com/dcc-mcp/dcc-cua/compare/v1.9.0...v1.9.1) (2026-09-14)


### Bug Fixes

* recover releases with distinct workflow and source commits ([704086e](https://github.com/dcc-mcp/dcc-cua/commit/704086e7f32967209e48a0f7f5d8d85feecbf322))
* retain native latest during component recovery ([189a9ce](https://github.com/dcc-mcp/dcc-cua/commit/189a9ce2f8f0ba5eb626cac3e0d1eabc50047393))

## [1.9.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.8.3...v1.9.0) (2026-09-13)


### Features

* add bounded continuity state and metrics ([8464aaa](https://github.com/dcc-mcp/dcc-cua/commit/8464aaa2f422c2adb4e79e84a3a516edb55ae8f0))
* add continuity chain contract ([a93c7b4](https://github.com/dcc-mcp/dcc-cua/commit/a93c7b4a08b57a116b0ba0104a239f135cbf3322))


### Bug Fixes

* preserve navigation receipts and bounded continuity completion history
* remove native action authorization popups

* align rust layout limit with test suite ([84c52cd](https://github.com/dcc-mcp/dcc-cua/commit/84c52cdabd98771834b5fce4555ad24d062ec414))
* cancel stale native confirmation prompts ([97dfb3a](https://github.com/dcc-mcp/dcc-cua/commit/97dfb3a1034a93b410912a41754d906b64ef619a))
* classify desktop captures as visual ([2f232dd](https://github.com/dcc-mcp/dcc-cua/commit/2f232ddd6771c70af3d91ed9ef1ddf5476006af6))
* move continuity tests to protocol test module ([24a97e7](https://github.com/dcc-mcp/dcc-cua/commit/24a97e710aaa9174e8b7b94340573fe95d432d9e))
* preserve desktop observation metrics ([0b69531](https://github.com/dcc-mcp/dcc-cua/commit/0b69531782d54ffdab26d57a47467338fca782f8))
* require sequential continuity epochs ([9ca6880](https://github.com/dcc-mcp/dcc-cua/commit/9ca6880adff381e120bdc7bdeba423f354517827))
* use rstest for continuity tests ([ed31f82](https://github.com/dcc-mcp/dcc-cua/commit/ed31f827ca579407701b28e6ba90df3a85e57866))
* validate semantic post snapshot mode ([01e6849](https://github.com/dcc-mcp/dcc-cua/commit/01e68492dd95c458bf182be8aad457e36758c6fc))


### Performance Improvements

* cache scoped Windows UI control paths

* expose host request latency metrics ([3990e9b](https://github.com/dcc-mcp/dcc-cua/commit/3990e9b49d688ecfb3415cce129482cd30eb2724))
* support semantic post-action snapshots ([cc01afd](https://github.com/dcc-mcp/dcc-cua/commit/cc01afda55d167e23006f3d48ccff01b0e54ce59))

## [1.8.3](https://github.com/dcc-mcp/dcc-cua/compare/v1.8.2...v1.8.3) (2026-09-10)


### Bug Fixes

* preserve typed observation timeout details ([3793c67](https://github.com/dcc-mcp/dcc-cua/commit/3793c6793ee77999e46fc965270871b738f80545))

## [1.8.2](https://github.com/dcc-mcp/dcc-cua/compare/v1.8.1...v1.8.2) (2026-09-08)


### Bug Fixes

* bound release ZIP resource usage ([#279](https://github.com/dcc-mcp/dcc-cua/issues/279)) ([33aa2eb](https://github.com/dcc-mcp/dcc-cua/commit/33aa2eb244928df017a31f26abba97ceb019e2cf))
* **capture:** suppress idle peer cursor overlays ([e531374](https://github.com/dcc-mcp/dcc-cua/commit/e5313748fa623f7467f9f629bf76e580a6a94756))
* **cli:** align window action tool contracts ([#284](https://github.com/dcc-mcp/dcc-cua/issues/284)) ([843a776](https://github.com/dcc-mcp/dcc-cua/commit/843a776ef66598e0de68a6276bbc2d67305b2509))
* **cli:** diagnose invalid pixels-only options ([b28804b](https://github.com/dcc-mcp/dcc-cua/commit/b28804b106cda8ccec038a8784b63d60060e7ca6))
* reject ambiguous Codex shell URL input ([#285](https://github.com/dcc-mcp/dcc-cua/issues/285)) ([983288d](https://github.com/dcc-mcp/dcc-cua/commit/983288dceb827a72c8e1abca78c3e03291c054c6))
* reject Windows reparse points in release validation ([7015fc3](https://github.com/dcc-mcp/dcc-cua/commit/7015fc33aeabb6b5cc952ec46402de1686ed1d7d))


### Performance Improvements

* avoid cloning cached accessibility trees ([fdda24e](https://github.com/dcc-mcp/dcc-cua/commit/fdda24e38203d0937ed61ce04e2cc98a646475c7))
* reduce idle MCP server threads ([#286](https://github.com/dcc-mcp/dcc-cua/issues/286)) ([41956c8](https://github.com/dcc-mcp/dcc-cua/commit/41956c8f0bf33fd36739656ba64cfa33a297ecde))

## [1.8.1](https://github.com/dcc-mcp/dcc-cua/compare/v1.8.0...v1.8.1) (2026-09-06)


### Bug Fixes

* make release recovery idempotent ([362cd22](https://github.com/dcc-mcp/dcc-cua/commit/362cd22358f617320a077abc6a822a41924363d4))
* update CUA SDK and unify dependency pins ([b25945e](https://github.com/dcc-mcp/dcc-cua/commit/b25945e00a1620cf350bdeb16a00077569beb9b7))


### Performance Improvements

* bound JSONL request lines ([#274](https://github.com/dcc-mcp/dcc-cua/issues/274)) ([5f1a5ff](https://github.com/dcc-mcp/dcc-cua/commit/5f1a5ff8190f4bdf4bcb4346d5d704c3313a9b4b))
* reuse release verification digests ([#275](https://github.com/dcc-mcp/dcc-cua/issues/275)) ([567f5d5](https://github.com/dcc-mcp/dcc-cua/commit/567f5d5d6af64a87f1bf0c5435deeb21ffb26743))

## [1.8.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.7.1...v1.8.0) (2026-08-31)


### Features

* add Unity runtime perception profile ([a7f0fd5](https://github.com/dcc-mcp/dcc-cua/commit/a7f0fd5788bc872c95d89231cd07a1aa78d747c6))

## [1.7.1](https://github.com/dcc-mcp/dcc-cua/compare/v1.7.0...v1.7.1) (2026-08-31)


### Bug Fixes

* support non-interactive updates and release assets ([#262](https://github.com/dcc-mcp/dcc-cua/issues/262)) ([a97130b](https://github.com/dcc-mcp/dcc-cua/commit/a97130b7fd1160aae4d46cbbcaa073606fd6a8ae))

## [1.7.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.6.2...v1.7.0) (2026-08-31)


### Features

* add protected task authorization ([4ec822a](https://github.com/dcc-mcp/dcc-cua/commit/4ec822a6fefda4ddfb14dc706c76581e5403ca17))
* delegate task authorization to agent hosts ([28ad532](https://github.com/dcc-mcp/dcc-cua/commit/28ad532e5e97bee1a5c86416a3cea816be623f22))


### Bug Fixes

* keep task authorization portable ([ec7f69e](https://github.com/dcc-mcp/dcc-cua/commit/ec7f69ebd9cd44bd072698b6a5204e59dc7bcce5))
* remove redundant task authorization gate ([#261](https://github.com/dcc-mcp/dcc-cua/issues/261)) ([013ac8b](https://github.com/dcc-mcp/dcc-cua/commit/013ac8b18546631cb0c44032148aa0f421ab5c28))

## [1.6.2](https://github.com/dcc-mcp/dcc-cua/compare/v1.6.1...v1.6.2) (2026-08-29)


### Bug Fixes

* stabilize packaged skill bytes ([c108724](https://github.com/dcc-mcp/dcc-cua/commit/c108724924c0e61dd8726f250cec6ab16f993c2f))

## [1.6.1](https://github.com/dcc-mcp/dcc-cua/compare/v1.6.0...v1.6.1) (2026-08-29)


### Bug Fixes

* stabilize release documentation bytes ([523ee29](https://github.com/dcc-mcp/dcc-cua/commit/523ee293f8b967f3925997789b1d0d1ca2902c96))

## [1.6.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.5.7...v1.6.0) (2026-08-29)


### Features

* allow external process termination ([2fad923](https://github.com/dcc-mcp/dcc-cua/commit/2fad923144db03d3b136f74b6b51bbb985a1c7d8))
* **cli:** add exact window selectors to scoped commands ([6afac39](https://github.com/dcc-mcp/dcc-cua/commit/6afac39dadb098a8cd473608fd58fdf82b90c816))
* **cli:** add exact-window pixel snapshots ([94635fb](https://github.com/dcc-mcp/dcc-cua/commit/94635fb7ee61734f8aacfabfe27edeeb876a4544))
* verify cross-client task authorization ([e138d0e](https://github.com/dcc-mcp/dcc-cua/commit/e138d0e05b817724336452c69d784930a2e0a6dc))


### Bug Fixes

* bind browser store readiness evidence ([b0c833b](https://github.com/dcc-mcp/dcc-cua/commit/b0c833bef735621b3de3833663a497f7801730c5))
* bind readiness to environment reviewers ([9d730b9](https://github.com/dcc-mcp/dcc-cua/commit/9d730b95e1e9137e9b9eaecdaf14fcdbd705f19f))
* bind store readiness to main ([a8afd3b](https://github.com/dcc-mcp/dcc-cua/commit/a8afd3bf22adef3acb9cbfc18716bd882352016e))
* **browser:** bind public navigation receipts ([808b1f0](https://github.com/dcc-mcp/dcc-cua/commit/808b1f0c8b9e7bdaff289a54d45108d0688fd70b))
* **browser:** preserve navigation failure receipts ([d8dcfaa](https://github.com/dcc-mcp/dcc-cua/commit/d8dcfaaf83a8990dd74dce050ec1744ed4f6e765))
* **browser:** verify foreground tab activation ([1727c5e](https://github.com/dcc-mcp/dcc-cua/commit/1727c5eae87a701746ec76ad6d7737e972ab105e))
* **browser:** verify navigation completion receipts ([ed235be](https://github.com/dcc-mcp/dcc-cua/commit/ed235bec7b40643ae77d51228001074d384df4ae))
* **ci:** freeze complete workflow execution surface ([c1db0a4](https://github.com/dcc-mcp/dcc-cua/commit/c1db0a4a2ab3e814d3db3bc8f45978ed9c4bb305))
* clarify authorization integration ownership ([e9db883](https://github.com/dcc-mcp/dcc-cua/commit/e9db88390b2b1245ef76d7715afe6782a6c31ae1))
* **cli:** emit command errors on stdout ([84958f9](https://github.com/dcc-mcp/dcc-cua/commit/84958f9cd42196e0c022a48123ab4c4e6b8fb381))
* **cli:** enforce structured stream boundaries ([af8a5d6](https://github.com/dcc-mcp/dcc-cua/commit/af8a5d66858a4281b22ed1a51137edb1c24c79cb))
* **client:** contain spawned host diagnostics ([eab0e1e](https://github.com/dcc-mcp/dcc-cua/commit/eab0e1e5c16b654c41255fdbfd2c36df1b3664c9))
* **cli:** gate Windows process helper ([274aca4](https://github.com/dcc-mcp/dcc-cua/commit/274aca4a90a1401f311a830874d5fee494541180))
* **cli:** harden exact window selector validation ([77efd84](https://github.com/dcc-mcp/dcc-cua/commit/77efd84f34e1d04197de1ad8b9166a1ad1720430))
* **cli:** preserve profile watch stream boundaries ([0d78729](https://github.com/dcc-mcp/dcc-cua/commit/0d78729f7bfe556054be99af6bebf47a303aca12))
* **cli:** preserve protocol failure boundaries ([5e5d420](https://github.com/dcc-mcp/dcc-cua/commit/5e5d42054fda56f2cdf078216e8a09a63d1716a1))
* **cli:** publish doctor diagnostics before shutdown ([238403a](https://github.com/dcc-mcp/dcc-cua/commit/238403a852a727735301f6a29c804d474dda2bce))
* **cli:** sanitize public command failures ([8ab88dc](https://github.com/dcc-mcp/dcc-cua/commit/8ab88dcb5f189cc5f0152c4b843930628bbf88bb))
* contain private worker diagnostics ([b6d6681](https://github.com/dcc-mcp/dcc-cua/commit/b6d668199a3c3b0480c614c0be699c777c7aff78))
* **core:** gate pixel capture by platform ([dc65d22](https://github.com/dcc-mcp/dcc-cua/commit/dc65d229ff9f8365dd0d734e167365a923b3d568))
* distinguish missing accessibility providers ([2db0d1e](https://github.com/dcc-mcp/dcc-cua/commit/2db0d1e8d090d5158ca332b275e7ad1f29208ef5))
* enforce owned capture exclusion ([04c39cb](https://github.com/dcc-mcp/dcc-cua/commit/04c39cb78c39cf36434aa9bb0b28ae4c18dabe2d))
* enforce snapshot coordinate space ([af834d2](https://github.com/dcc-mcp/dcc-cua/commit/af834d2feccf98016bdb30a98812d94895e0340f))
* exclude invalid profiles from default listing ([2862fe9](https://github.com/dcc-mcp/dcc-cua/commit/2862fe9e70ca2447502f27a53b91e084c3d5a6ee))
* fail closed browser store readiness ([6630c96](https://github.com/dcc-mcp/dcc-cua/commit/6630c96d99494d9ef747f9444ae9c542de1b8d27))
* harden browser readiness CI contract ([3c9ba11](https://github.com/dcc-mcp/dcc-cua/commit/3c9ba11e95a34e6ef5f66c3203e3aabdbc33b014))
* harden browser readiness failure contracts ([f9c1574](https://github.com/dcc-mcp/dcc-cua/commit/f9c157440e33da78410c42948aeb5a97613723f1))
* harden browser readiness redaction ([dd969c4](https://github.com/dcc-mcp/dcc-cua/commit/dd969c4401ffd9b2126c00be418a11d6b89d59af))
* harden browser store ownership reads ([331a78e](https://github.com/dcc-mcp/dcc-cua/commit/331a78e3822e94bd1b4e85d209032f7e16f36768))
* harden browser store readiness contracts ([004055c](https://github.com/dcc-mcp/dcc-cua/commit/004055c224ec0b7cca32a3657dc29e0399d2e411))
* harden CI artifact identity gates ([988e191](https://github.com/dcc-mcp/dcc-cua/commit/988e1918cc863332880298efe4769b4a52148e0a))
* harden exact-window pixel publication ([cb743d8](https://github.com/dcc-mcp/dcc-cua/commit/cb743d802b65d64d598c8ad5b1cbc6cc950ccf4b))
* preserve cross-platform pixel fallback ([c8d9462](https://github.com/dcc-mcp/dcc-cua/commit/c8d94626c35d8cd9f0d7b4090f85b66e2f81dd6e))
* preserve immutable CI readiness contract ([96d4a9d](https://github.com/dcc-mcp/dcc-cua/commit/96d4a9d9192de087ea672628c7aacd6f1ba8db17))
* preserve snapshots after activation refusal ([fff88a7](https://github.com/dcc-mcp/dcc-cua/commit/fff88a724e61c4b2ebd2853c0edfee4f20c8b4cd))
* report unavailable trusted authorization integration ([a96cfae](https://github.com/dcc-mcp/dcc-cua/commit/a96cfae615139318f497b51a33dac46104c0955c))
* retry foreground clicks before dispatch ([2793758](https://github.com/dcc-mcp/dcc-cua/commit/27937581ededc24e609e768399bb428dd8e223c3))

## [1.5.7](https://github.com/dcc-mcp/dcc-cua/compare/v1.5.6...v1.5.7) (2026-08-26)


### Bug Fixes

* bind release refresh to exact main ([e278aa0](https://github.com/dcc-mcp/dcc-cua/commit/e278aa0f12943334e41ad910bd544ddadb366cab))
* confirm unsafe keyboard chords ([f8e69e4](https://github.com/dcc-mcp/dcc-cua/commit/f8e69e4663b372b1ed1b15748e472a00b1ccc50e))
* enforce keyboard policy before semantic routing ([e3a4df0](https://github.com/dcc-mcp/dcc-cua/commit/e3a4df04c9a3fe548e7df1cf3a78c34e29aa2204))
* grant release dispatch permission ([a53cb95](https://github.com/dcc-mcp/dcc-cua/commit/a53cb95dd4af307e3015de6345ee86bceeae48a6))
* harden release refresh contracts ([63b7ec8](https://github.com/dcc-mcp/dcc-cua/commit/63b7ec802f8c90f3f06074e3f2726bdedad039de))
* honor task grants for keyboard input ([#209](https://github.com/dcc-mcp/dcc-cua/issues/209)) ([d749c5c](https://github.com/dcc-mcp/dcc-cua/commit/d749c5c98617097dda796a9df33fdacbd5fd12e5))
* normalize PowerShell release diagnostics ([f4ea5d3](https://github.com/dcc-mcp/dcc-cua/commit/f4ea5d3597ae78c121ced09a02a50e27c71cebb0))
* reject unsafe release archive paths ([012b616](https://github.com/dcc-mcp/dcc-cua/commit/012b616434f90f0c7be13c41a512e13a520019c7))
* validate extension assets before publish ([e302d69](https://github.com/dcc-mcp/dcc-cua/commit/e302d69267c53218686a19ccdab1a201339fa3a7))
* verify immutable release transport ([ebc5d40](https://github.com/dcc-mcp/dcc-cua/commit/ebc5d40539a512d2d9f82767b3b82202698dd66b))

## [1.5.6](https://github.com/dcc-mcp/dcc-cua/compare/v1.5.5...v1.5.6) (2026-08-25)


### Bug Fixes

* honor task grants for ordinary pointer input ([#207](https://github.com/dcc-mcp/dcc-cua/issues/207)) ([f00820f](https://github.com/dcc-mcp/dcc-cua/commit/f00820fe8cf569dda534fba33a03d08b2d957edf))

## [1.5.5](https://github.com/dcc-mcp/dcc-cua/compare/v1.5.4...v1.5.5) (2026-08-25)


### Bug Fixes

* skip redundant navigation confirmations ([806dd0e](https://github.com/dcc-mcp/dcc-cua/commit/806dd0ef9b427d61193d13d111a42ad8139dfb57))

## [1.5.4](https://github.com/dcc-mcp/dcc-cua/compare/v1.5.3...v1.5.4) (2026-08-24)


### Bug Fixes

* extend bounded UIA worker startup ([#204](https://github.com/dcc-mcp/dcc-cua/issues/204)) ([4d46c5b](https://github.com/dcc-mcp/dcc-cua/commit/4d46c5b50bbda73cced1315d288ab270a43a52a9))
* serialize Windows UIA fixtures ([#202](https://github.com/dcc-mcp/dcc-cua/issues/202)) ([ec74a4c](https://github.com/dcc-mcp/dcc-cua/commit/ec74a4c399ceaf6ed4ae497da03e7198bf1fa2e1))

## [1.5.3](https://github.com/dcc-mcp/dcc-cua/compare/v1.5.2...v1.5.3) (2026-08-24)


### Bug Fixes

* retain semantic browser page origin ([#199](https://github.com/dcc-mcp/dcc-cua/issues/199)) ([9899a2f](https://github.com/dcc-mcp/dcc-cua/commit/9899a2f6c6259ba6f722a8ed3b2b6389d34f00f6))

## [1.5.2](https://github.com/dcc-mcp/dcc-cua/compare/v1.5.1...v1.5.2) (2026-08-24)


### Bug Fixes

* bind browser task runtime sessions ([#196](https://github.com/dcc-mcp/dcc-cua/issues/196)) ([c520ad4](https://github.com/dcc-mcp/dcc-cua/commit/c520ad47469558c68aa184e32aa6bfb073ef9985))

## [1.5.1](https://github.com/dcc-mcp/dcc-cua/compare/v1.5.0...v1.5.1) (2026-08-24)


### Bug Fixes

* accept namespaced browser task sessions ([#194](https://github.com/dcc-mcp/dcc-cua/issues/194)) ([9407b36](https://github.com/dcc-mcp/dcc-cua/commit/9407b36e22573b513504985d90e286fd50bc9966))
* preserve native latest release ([#189](https://github.com/dcc-mcp/dcc-cua/issues/189)) ([ae26331](https://github.com/dcc-mcp/dcc-cua/commit/ae26331840a9e0c27d2bc67f4f2c169e1126a417))
* publish Intel macOS release assets ([#192](https://github.com/dcc-mcp/dcc-cua/issues/192)) ([f81be0a](https://github.com/dcc-mcp/dcc-cua/commit/f81be0addfb5482ef05c47db9eae4bec40a5a447))

## [1.5.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.4.0...v1.5.0) (2026-08-24)


### Features

* add browser store credential preflight ([8fc6f9e](https://github.com/dcc-mcp/dcc-cua/commit/8fc6f9ed90dc98653990ee96dbd2832bf19e0492))
* authorize sensitive actions with user confirmation ([74a5b39](https://github.com/dcc-mcp/dcc-cua/commit/74a5b393ede268e139b3de70d2be6883c0eb1f9d))
* automate browser store publishing ([9c777e3](https://github.com/dcc-mcp/dcc-cua/commit/9c777e32540d8bdb47ac012f12776183de911b8c))
* keep credentials outside host ipc ([84b6144](https://github.com/dcc-mcp/dcc-cua/commit/84b6144691e33f88bacc1c3ec27d4cacbd66726a))
* land task-scoped user authorization ([7d1fbf2](https://github.com/dcc-mcp/dcc-cua/commit/7d1fbf216fab2c8a1a48079d99b16a8abbba231e))


### Bug Fixes

* bind browser prepare to task authorization ([ac417b3](https://github.com/dcc-mcp/dcc-cua/commit/ac417b35156d7918346f95b7c7d00e01ed7de2b3))
* close task authorization action schema ([245d41b](https://github.com/dcc-mcp/dcc-cua/commit/245d41b80af2063e46023c73f7451fb69e104816))
* disambiguate repeated browser consent ([08c47ac](https://github.com/dcc-mcp/dcc-cua/commit/08c47ac45aba08bc562691074c3fc1275c3c7bd6))
* improve CLI version and update checks ([f0bd6cb](https://github.com/dcc-mcp/dcc-cua/commit/f0bd6cbdb8979f308537a1d6fb49f31071f164cc))
* keep host-jsonl alive after output errors ([c035e07](https://github.com/dcc-mcp/dcc-cua/commit/c035e075ec4794f566bc29201706472b420f651c))
* support UIA expandable controls ([55e968b](https://github.com/dcc-mcp/dcc-cua/commit/55e968b09816f246391a7bf9cedfc00916df32e6))

## [1.4.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.3.3...v1.4.0) (2026-08-22)


### Features

* add persistent browser provider sessions ([2cd9919](https://github.com/dcc-mcp/dcc-cua/commit/2cd991993e8e278d4220589c6a33cb4d510188f3))
* extract reusable profile services ([#151](https://github.com/dcc-mcp/dcc-cua/issues/151)) ([cbf22e3](https://github.com/dcc-mcp/dcc-cua/commit/cbf22e3c578e8252dc4bfa052d7c38f9241b8037))


### Bug Fixes

* add typed computer use error contracts ([a5e0867](https://github.com/dcc-mcp/dcc-cua/commit/a5e0867dde9205b51ad5532a7cacb835455d30c6))
* align browser extension protocol contracts ([5b02594](https://github.com/dcc-mcp/dcc-cua/commit/5b02594ca1292ee795dca8837db9cdd43afe89b5))
* align safety lifecycle contracts ([#154](https://github.com/dcc-mcp/dcc-cua/issues/154)) ([a112433](https://github.com/dcc-mcp/dcc-cua/commit/a1124332bc186216b35190b7c1657553f197ffb4))
* bind exact captures to process identity ([d8b998a](https://github.com/dcc-mcp/dcc-cua/commit/d8b998ae2e77b2e2f41c1a9f6d4036fb912476c2))
* centralize sensitive application policy ([26f0c0b](https://github.com/dcc-mcp/dcc-cua/commit/26f0c0bbf666dac607638d2eef7416f6cd4f3229))
* consume equals-form cli flags consistently ([2b12709](https://github.com/dcc-mcp/dcc-cua/commit/2b1270917c31793c2eef4b90d0da81997d2edde6))
* eliminate error message control flow ([899d17f](https://github.com/dcc-mcp/dcc-cua/commit/899d17fb1d8b916064c500242bde3daeef3f1459))
* enforce desktop observation fencing in core ([5c9ccf5](https://github.com/dcc-mcp/dcc-cua/commit/5c9ccf5eba78060247565cae2c3d990772568cd0))
* enforce unscoped native tool policy ([f0d7c37](https://github.com/dcc-mcp/dcc-cua/commit/f0d7c371c699a9d64333f8cffa934995e709dd38))
* fail closed on invalid semantic profiles ([e6dadb3](https://github.com/dcc-mcp/dcc-cua/commit/e6dadb36fe1e621e40b2e077e67520838e661244))
* harden runtime lifecycle cleanup ([#153](https://github.com/dcc-mcp/dcc-cua/issues/153)) ([dd7cd4f](https://github.com/dcc-mcp/dcc-cua/commit/dd7cd4fe92ccde0a3aabd34fafadabf1559943f6))
* harden Windows named pipe identity ([09445d0](https://github.com/dcc-mcp/dcc-cua/commit/09445d0c720cec44f669b6388294a2f89cc32674))
* harden Windows UIA worker protocol ([c7dcd5e](https://github.com/dcc-mcp/dcc-cua/commit/c7dcd5e7b057f1fcd92699b691886ca2866963e5))
* honor hotkey modifiers across input routes ([92911c4](https://github.com/dcc-mcp/dcc-cua/commit/92911c432258cffdb4609139d20484d054a40dc1))
* make Escape hook lifecycle restartable ([4e922ea](https://github.com/dcc-mcp/dcc-cua/commit/4e922ea12c53f30c7971ce724fbc1e0ae7b472a6))
* preserve shared image handoffs ([4be1c83](https://github.com/dcc-mcp/dcc-cua/commit/4be1c839bfbac9c799a15e55ebc47e7e22522ea6))
* rebuild release PR from current main ([#157](https://github.com/dcc-mcp/dcc-cua/issues/157)) ([7734204](https://github.com/dcc-mcp/dcc-cua/commit/77342049e235eb04d04a2b1e03e3ff73e207d73a))
* satisfy cross-platform clippy ([69e75de](https://github.com/dcc-mcp/dcc-cua/commit/69e75de260606633292a2c06b4258bf4a9834f83))
* unpin browser extension releases ([22f0833](https://github.com/dcc-mcp/dcc-cua/commit/22f083367bff3fcc4ad8d09f72d0cf28d5bf2224))


### Performance Improvements

* bound observation image hot paths ([#155](https://github.com/dcc-mcp/dcc-cua/issues/155)) ([9a1f9ba](https://github.com/dcc-mcp/dcc-cua/commit/9a1f9ba5bdef207ee73a960ab3661ef7692bcc9d))

## [1.3.3](https://github.com/dcc-mcp/dcc-cua/compare/v1.3.2...v1.3.3) (2026-08-21)


### Bug Fixes

* **browser:** allow bounded semantic snapshot proofs ([58d1f93](https://github.com/dcc-mcp/dcc-cua/commit/58d1f93277edddd46769ba2dd7bc99d6d230c607))
* **browser:** allow existing-profile bind reconnect ([d2ef726](https://github.com/dcc-mcp/dcc-cua/commit/d2ef7269991e19e9a4dda07902edb07c3f3f0f99))
* **browser:** bound typed browser request deadlines ([d009004](https://github.com/dcc-mcp/dcc-cua/commit/d009004466a62c0716a8701d23ac568158789537))
* **browser:** prove existing-profile socket readiness ([a7f1307](https://github.com/dcc-mcp/dcc-cua/commit/a7f1307efdee8aac151062c2f2af8b3701fee74d))
* **browser:** scope repeated semantic actions exactly ([06c173b](https://github.com/dcc-mcp/dcc-cua/commit/06c173b0f62ddd460c1ce80edaf2e4e06e5ab51f))
* **window:** restore minimized bootstrap targets ([8e2f9d9](https://github.com/dcc-mcp/dcc-cua/commit/8e2f9d93e3a23a01a8aea98466c9fbd97d4974a9))

## [1.3.2](https://github.com/dcc-mcp/dcc-cua/compare/v1.3.1...v1.3.2) (2026-08-20)


### Bug Fixes

* rebind browser evidence after session refresh ([6a91f19](https://github.com/dcc-mcp/dcc-cua/commit/6a91f19940c9d1108642258e9e875636f97650ae))
* repair release metadata contracts ([0c4095d](https://github.com/dcc-mcp/dcc-cua/commit/0c4095dc2bf821962cadeb11e94f37668c1fe969))
* restore Chrome existing-profile preparation ([90b491a](https://github.com/dcc-mcp/dcc-cua/commit/90b491a9180e9447d9580b8ac349091b4b32b7c5))

## [1.3.1](https://github.com/dcc-mcp/dcc-cua/compare/v1.3.0...v1.3.1) (2026-08-16)


### Bug Fixes

* survive GitHub API rate-limit 403 in update ([2cf23cf](https://github.com/dcc-mcp/dcc-cua/commit/2cf23cfe5c4883e25699f2db39cf1e6f7cfff8ba))
* survive GitHub API rate-limit 403 in update ([1d0271b](https://github.com/dcc-mcp/dcc-cua/commit/1d0271bcf23c2bee367e3d9d3a621f0e55759f4f))

## [1.3.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.2.0...v1.3.0) (2026-08-16)


### Features

* add responsive banner skins ([fb1a6ff](https://github.com/dcc-mcp/dcc-cua/commit/fb1a6fff01748a6de32c3f9d7d80120ab5a4a176))
* add trusted action confirmation boundary ([f42ed75](https://github.com/dcc-mcp/dcc-cua/commit/f42ed75375c05ae7a6ef1649b6463c86036ed9a2))


### Bug Fixes

* advertise localized browser setup contract ([8256af9](https://github.com/dcc-mcp/dcc-cua/commit/8256af94442eef730e8ac54c7601a151aa2e456e))
* bound Windows application launch deadline ([4c180fa](https://github.com/dcc-mcp/dcc-cua/commit/4c180fa6884e8d4e21e6c4b8098b0924f1c9a091))
* fail closed on ambiguous window capture ([78f2b7e](https://github.com/dcc-mcp/dcc-cua/commit/78f2b7e4c69a3b1e95339b594857d2594b5c2d56))
* fail closed on invalid input dispatch ([#102](https://github.com/dcc-mcp/dcc-cua/issues/102)) ([5d5d683](https://github.com/dcc-mcp/dcc-cua/commit/5d5d683aa5c7af9e777f2a9453e66c9d7a565de7))
* pin foreground-proven browser setup ([9b98a83](https://github.com/dcc-mcp/dcc-cua/commit/9b98a83fdcf59aa33966afceac4912aa3ee36c96))
* pin hardened localized browser proof ([beb64c5](https://github.com/dcc-mcp/dcc-cua/commit/beb64c51772b4b0798a30a034f50aaade7a7e389))
* pin native browser tab invocation ([c72b25d](https://github.com/dcc-mcp/dcc-cua/commit/c72b25decc887b8e9441f145fafa2839710f02f2))
* pin pre-enabled browser endpoint proof ([9c67598](https://github.com/dcc-mcp/dcc-cua/commit/9c675989ed44f5e291b8ad430f26eda0c18c1f0c))
* preserve target frame during activation ([4351654](https://github.com/dcc-mcp/dcc-cua/commit/4351654ae318cd2ac2f1483cc16a0cb684ab06e0))
* satisfy host layout policy ([6f290b9](https://github.com/dcc-mcp/dcc-cua/commit/6f290b9f6af3fd5d2c6dd92e91ea9100a27e47a7))
* satisfy Windows capture test layout ([31b3f94](https://github.com/dcc-mcp/dcc-cua/commit/31b3f94a287d3f715e2075b0d7fa717773765044))
* support localized Chromium target proof ([1f7e93f](https://github.com/dcc-mcp/dcc-cua/commit/1f7e93f3d07eaae057b565316372348a61289847))

## [1.2.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.1.6...v1.2.0) (2026-08-13)


### Features

* add MCP image results for host JSONL ([d883758](https://github.com/dcc-mcp/dcc-cua/commit/d8837581994b780122ed21f9f8f293135876a815))


### Bug Fixes

* bound degraded window shutdown ([57ad8f8](https://github.com/dcc-mcp/dcc-cua/commit/57ad8f83951274473101092595812495e1faf9e7))
* tolerate delayed control banner startup ([95a8265](https://github.com/dcc-mcp/dcc-cua/commit/95a82651017b2c8c1f81dab22b2feea4a50fb4f2))

## [1.1.6](https://github.com/dcc-mcp/dcc-cua/compare/v1.1.5...v1.1.6) (2026-08-13)


### Bug Fixes

* preserve JSONL shared-memory snapshots ([#94](https://github.com/dcc-mcp/dcc-cua/issues/94)) ([9590d92](https://github.com/dcc-mcp/dcc-cua/commit/9590d9268dea4283e69f50b410ba2f55247d488a))

## [1.1.5](https://github.com/dcc-mcp/dcc-cua/compare/v1.1.4...v1.1.5) (2026-08-13)


### Bug Fixes

* normalize host keyboard action aliases ([cfb70e3](https://github.com/dcc-mcp/dcc-cua/commit/cfb70e3eb1eab38699520fc9e3d68ad9b9d15e0d))

## [1.1.4](https://github.com/dcc-mcp/dcc-cua/compare/v1.1.3...v1.1.4) (2026-08-13)


### Bug Fixes

* scale foreground input coordinates ([df9f806](https://github.com/dcc-mcp/dcc-cua/commit/df9f80697a82c5daa95a02dd130d58042108bdc0))

## [1.1.3](https://github.com/dcc-mcp/dcc-cua/compare/v1.1.2...v1.1.3) (2026-08-13)


### Bug Fixes

* normalize raw keyboard action aliases ([#86](https://github.com/dcc-mcp/dcc-cua/issues/86)) ([17d6ed7](https://github.com/dcc-mcp/dcc-cua/commit/17d6ed74ebda9a6495c5d22eec3a0260be43b9b0))
* preserve foreground cursor continuity ([e0f58a5](https://github.com/dcc-mcp/dcc-cua/commit/e0f58a5906680755e94bceffd420aef0bc2ccab4))

## [1.1.2](https://github.com/dcc-mcp/dcc-cua/compare/v1.1.1...v1.1.2) (2026-08-13)


### Bug Fixes

* register foreground action routing ([f8924d7](https://github.com/dcc-mcp/dcc-cua/commit/f8924d79e30806985c5dc2fa57ddbd643e277d3a))

## [1.1.1](https://github.com/dcc-mcp/dcc-cua/compare/v1.1.0...v1.1.1) (2026-08-13)


### Bug Fixes

* preserve local action continuity ([#80](https://github.com/dcc-mcp/dcc-cua/issues/80)) ([1381a04](https://github.com/dcc-mcp/dcc-cua/commit/1381a0420773ba8d13603edf969f6b91e8cd7154))

## [1.1.0](https://github.com/dcc-mcp/dcc-cua/compare/v1.0.3...v1.1.0) (2026-08-12)


### Features

* add restore activate command ([#78](https://github.com/dcc-mcp/dcc-cua/issues/78)) ([5865b42](https://github.com/dcc-mcp/dcc-cua/commit/5865b4293e3b93a7565653d702f0ecfa9e28eb93))

## [1.0.3](https://github.com/dcc-mcp/dcc-cua/compare/v1.0.2...v1.0.3) (2026-08-12)


### Bug Fixes

* **cli:** preserve visible snapshot coordinate space ([#76](https://github.com/dcc-mcp/dcc-cua/issues/76)) ([e925bf3](https://github.com/dcc-mcp/dcc-cua/commit/e925bf30a73780840610da38352096fa7819f1b1))

## [1.0.2](https://github.com/dcc-mcp/dcc-cua/compare/v1.0.1...v1.0.2) (2026-08-12)


### Bug Fixes

* honor input delivery and reject stale hosts ([#74](https://github.com/dcc-mcp/dcc-cua/issues/74)) ([70b9252](https://github.com/dcc-mcp/dcc-cua/commit/70b925247d42b796dad00a39cbe48e464b914e9e))

## [1.0.1](https://github.com/dcc-mcp/dcc-cua/compare/v1.0.0...v1.0.1) (2026-08-12)


### Bug Fixes

* align install manifest identity ([#72](https://github.com/dcc-mcp/dcc-cua/issues/72)) ([493194e](https://github.com/dcc-mcp/dcc-cua/commit/493194e8a126e3c80e8b86342b3dfe3219174c8e))

## [1.0.0](https://github.com/dcc-mcp/dcc-cua/compare/v0.6.0...v1.0.0) (2026-08-12)


### ⚠ BREAKING CHANGES

* generalize profile packages and context ([#71](https://github.com/dcc-mcp/dcc-cua/issues/71))

### Features

* add profile startup context ([#69](https://github.com/dcc-mcp/dcc-cua/issues/69)) ([898941e](https://github.com/dcc-mcp/dcc-cua/commit/898941e8043fbf7c940aa7584a02843853810ea0))
* generalize profile packages and context ([#71](https://github.com/dcc-mcp/dcc-cua/issues/71)) ([d65b28e](https://github.com/dcc-mcp/dcc-cua/commit/d65b28e205c016ae6c0cc8608f83cc6888c3309c))

## [0.6.0](https://github.com/dcc-mcp/dcc-cua/compare/v0.5.3...v0.6.0) (2026-08-12)


### Features

* **host:** advertise multi-agent session concurrency ([6a6cfab](https://github.com/dcc-mcp/dcc-cua/commit/6a6cfab5a54e06e08f0fa0ebfde80859263d5ade))

## [0.5.3](https://github.com/dcc-mcp/dcc-cua/compare/v0.5.2...v0.5.3) (2026-08-12)


### Bug Fixes

* follow owned modal windows with explicit rebind ([#64](https://github.com/dcc-mcp/dcc-cua/issues/64)) ([8066f2e](https://github.com/dcc-mcp/dcc-cua/commit/8066f2e9fd57f36b9ed17d78ee20f035eaa28422))
* **windows:** synchronize foreground activation before input ([#66](https://github.com/dcc-mcp/dcc-cua/issues/66)) ([9e00a47](https://github.com/dcc-mcp/dcc-cua/commit/9e00a473c5f2fe210d0751b027b8028455ac445d))

## [0.5.2](https://github.com/dcc-mcp/dcc-cua/compare/v0.5.1...v0.5.2) (2026-08-12)


### Bug Fixes

* clarify Windows CUA fallback contracts ([7c35660](https://github.com/dcc-mcp/dcc-cua/commit/7c356600b00c871fc0635dfafd3f809431898afe))
* **windows:** activate exact windows across input threads ([#63](https://github.com/dcc-mcp/dcc-cua/issues/63)) ([936704a](https://github.com/dcc-mcp/dcc-cua/commit/936704ae93df42c871c314f313b1cd4d9b88e0ea))

## [0.5.1](https://github.com/dcc-mcp/dcc-cua/compare/v0.5.0...v0.5.1) (2026-08-12)


### Bug Fixes

* expose route-specific diagnostics readiness ([#56](https://github.com/dcc-mcp/dcc-cua/issues/56)) ([9b35f96](https://github.com/dcc-mcp/dcc-cua/commit/9b35f967f330310761d83f74bb3ffed19ae5bedd))

## [0.5.0](https://github.com/dcc-mcp/dcc-cua/compare/v0.4.0...v0.5.0) (2026-08-12)


### Features

* add shijie qunchao profile example ([b266740](https://github.com/dcc-mcp/dcc-cua/commit/b266740bacc7e34dc995e83dcd0eaa790786ffd6))


### Bug Fixes

* harden exact Windows UI recovery ([a44725c](https://github.com/dcc-mcp/dcc-cua/commit/a44725ce4065c44642eec75bd0479ff6809d40c3))
* keep held key input within layout limits ([b360f97](https://github.com/dcc-mcp/dcc-cua/commit/b360f97efd99eab9030e4b35fea0af914836fa05))
* make held game input interruptible ([09774f7](https://github.com/dcc-mcp/dcc-cua/commit/09774f734f703ea7c8fbeb1bffdc0b572133bbe6))
* recover read-only UIA snapshots ([#55](https://github.com/dcc-mcp/dcc-cua/issues/55)) ([88dc586](https://github.com/dcc-mcp/dcc-cua/commit/88dc5867ae967e5f71c9cf53c6361a25b7ce0def))
* release workspace-wide changes ([09445d2](https://github.com/dcc-mcp/dcc-cua/commit/09445d2538807b6c2e4adea37d3d4caa00ac5269))
* stabilize realtime game input and banner visibility ([56bb6de](https://github.com/dcc-mcp/dcc-cua/commit/56bb6dee30582ceb34590381d649c59309c7f1a2))
* support persistent game input control ([25105f4](https://github.com/dcc-mcp/dcc-cua/commit/25105f47c5a0614ce6865c282081d75b8935b91f))
* sync Windows workspace features ([e69ec2d](https://github.com/dcc-mcp/dcc-cua/commit/e69ec2d918cd247a23f1224f1208b9685f4183d0))
* use valid root release anchor ([#53](https://github.com/dcc-mcp/dcc-cua/issues/53)) ([e5db2e5](https://github.com/dcc-mcp/dcc-cua/commit/e5db2e5238b218b328c02e55905c91ea4972bc30))

## Changelog

All notable changes to `dcc-cua` are tracked here by release-please.
