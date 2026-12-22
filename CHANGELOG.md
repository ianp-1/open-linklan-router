# Changelog

## 1.4.0 (2026-12-22)


### Features

* **ui:** remove Travel Scenes across all surfaces, sync iOS/LCD parity, and track version.txt (#156) (471b544)

## 1.3.1 (2026-12-22)


### Bug Fixes

* **sim/api:** include disabled packages in pm list -d and serialize forwarder queue writes (#153) (2b8b722)

## 1.3.0 (2026-12-22)


### Features

* **api:** add native rustls HTTPS listener with HTTP/2 and hot-reloading certs (#122) (069ea7e)
* **auth:** add Remember me option with 30-day persistent sessions (#125) (7ef9bb8)
* **autonomy:** add multi-eSIM failover, travel scenes, alert bus, speedtest, iOS 27 Live Activities, and LCD quick ops (#111) (93ecdcc)
* **controls:** add LA7-5G hardware controls remapping across API, LCD, Web, iOS, CLI, and TLA+ (#119) (7e76ff7)
* **net:** add active diagnostics, quotas, firewall/QoS, auth controls, and iOS parity (#106) (c7d90a4)
* **notifications:** add PWA VAPID web push, live notification center, and FlareStore iOS alerts (#120) (bca7fbe)
* **platform:** add data-plane tuner, Wi-Fi 6 ACS, HTB QoS, ad-blocker, WireGuard, Desk Battery Care, and Thermal Governor (#109) (65faa9b)
* **sim:** LA7-5G OEM parity, full 2xx coverage, iOS and nightly ceiling CI (#110) (618c36e)
* **ui:** fix messaging, charging badge, alerts, backup profiles, and search (#131) (04febba)
* **ui:** move signal optimization to background with plain-English controls (#127) (ea062a1)
* **ui:** polish Web, iOS, and 240x320 LCD UI across all surfaces (#124) (5be71e8)
* **ui:** reorganize sidebar navigation, grouped settings, and standardized cards (#128) (373bd58)
* **ui:** simplify Web and iOS UI with hints, replace iOS demo launch with connection flow, and fix view-switching cache (#123) (7b494ba)
* **wifi:** add RAM-only MT6635 SoftAP TX power control (#108) (a0fe51e)


### Bug Fixes

* **ci:** always rebuild HEAD release binary and use version.txt for beta OTA (#151) (a977e4c)
* **ci:** fix ceiling runner races, zig seed-rng cross-compile, and netns sysctl (#115) (8601cdf)
* **ci:** pin ceiling-nightly to ceiling runner and bootstrap first-run caches (#113) (e1c0f2a)
* **controls:** keep persistent uinput wake device open while grabbing evdev (#126) (5134fa1)
* **controls:** place Both (Chord) between Power and Side on LA7-5G diagram (#121) (d26e943)
* **debloat:** keep stopped_services WAL intact until reconcile_startup finishes (#152) (d339c23)
* **deps:** update all dependencies (#146) (5a07ae3)
* **modem:** align MT6877 AT parity, OEM hostapd props, and netns timeout (#116) (376e290)
* **modem:** resolve LA7-5G OEM parity bugs across E5GOPT, WireGuard, SoftAP, and sim-la7 (#112) (985927c)
* **power:** fix clmutt -1 throttle parsing and separate device draw from charging speed (#118) (b28fac7)
* remove hardcoded values and bind all surfaces to live state (#145) (20db0a9)
* **sim:** build Alpine aarch64 rootfs with native apk.static without qemu chroot (#114) (6ab81f6)
* stop SSE from resetting battery limit draft and show active cellular RAT badge (#129) (d5bac9d)


### Performance Improvements

* **ci:** integrate coverage and ceiling gates with parallel fast CI (#105) (13896c1)
* **ci:** parallelize ceiling tiers, decompose WanFailover, and eliminate duplicate builds (#117) (ad74891)
* **ios:** consolidate boilerplate and eliminate date, SSE, and Observation hot-path churn (#147) (71be0d3)
* **lcd-sim-ci-docs:** optimize LCD/boot-stub/sim/CI, harden faults, and compile prose guards (#149) (c83775d)
* reduce router RAM footprint, binary size, and idle battery drain (#132) (0fd381c)
* **rust:** optimize API/CLI hot paths, harden P0/P1 safety, and add TLA+ specs (#150) (c74805a)
* **web:** consolidate UI primitives, optimize hot paths, and harden SSE/bootstrap sync (#148) (4841350)

## 1.2.0 (2026-12-20)


### Features

* **brand:** match web favicon and sidebar icon to IPA icon (#93) (11a1eab)
* **cli:** add host-side linklan CLI, curated MCP server, and API hardening (#98) (d13e0c4)
* **ios:** prefer direct router connection over Tailscale (#94) (49c6866)
* **modem:** implement real SIM switching, PLMN/APN/RF controls, eSIM fixes, and strict FakeRild (#101) (b2c245c)
* **rf:** add autonomous cellular RF engine, TLA+ model, and Signal-Finder across Web, iOS, and LCD (#103) (1cc25d2)
* **sim:** add maximum-fidelity LA7-5G ceiling tiers and completeness gates (#97) (4f08cf2)
* **ui:** simplify web, mobile, and iOS surfaces and automate UI checks (#95) (2b4a25b)
* **wifi:** implement real SoftAP controls and boot-stub contract guardrails (#96) (0e44db8)


### Bug Fixes

* **ci:** scope push gitleaks scan to HEAD branch history (#100) (cce844f)
