# Elsewire Desktop

Elsewire Desktop 1.0.0 is a modified version of [Telegram Desktop 7.5.3](https://github.com/telegramdesktop/tdesktop/releases/tag/v7.5.3), copyright © 2014–2026 The Telegram Desktop Authors. Elsewire is independent of Telegram. It does not use Telegram accounts or services.

On 17 December 2026 Elsewire contributors adapted the application to use Elsewire authentication and messaging through a local worker, changed the branding, separated runtime storage, and disabled Telegram transport, web views, updates, crash reporting and protocol registration. This includes changes to link handling and web views in [Desktop App Toolkit](https://github.com/desktop-app/legal/blob/master/LEGAL), copyright © 2014–2026 The Desktop App Toolkit Authors.

On 17 December 2026 Elsewire contributors updated the application display version and Windows version resources for 1.0.0. The worker now bounds synchronization on slow connections to preserve confirmed receipts. The upstream internal compatibility number remains unchanged.

The modified desktop application and its integration patches are available under the GNU General Public License, version 3 or later. See [LICENSE](LICENSE) and the original [LEGAL](LEGAL). The OpenSSL linking permission described in LEGAL also applies to the Elsewire modifications. The separate Rust worker in Cargo.toml and src remains under the [Apache License 2.0](LICENSE-APACHE). Third-party libraries and artwork retain their respective notices and licenses. The complete upstream source archive includes component notices.

This software comes without warranty. For build instructions and the pinned upstream archive see [BUILDING.md](BUILDING.md).
