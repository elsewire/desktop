# Elsewire Desktop

Exchange direct text messages with other accounts on your Elsewire instance from Linux or Windows. This Rust client by **Zero HQ** works with [Android 0.4.0](https://github.com/elsewire/android/tree/v0.4.0) and the existing [self-hosted stack](https://github.com/elsewire/standalone/tree/v0.5.0).

**0.5.0 is a source preview.** Use disposable accounts on a private test server. The operator can read messages. Elsewire has no end-to-end encryption. For files, groups, channels, profile management, key files and passkeys, use Android.

## Build and run

Use Git, Rust 1.100.1 with Cargo and `protoc` 3.21.12 on your PATH. You need a graphical session with OpenGL.

- **Linux x86_64** · Use a C toolchain and pkg-config. On Ubuntu 26.04 with X11, check that `libxkbcommon-x11-0` is installed if the window fails to open.
- **Windows x64** · For the MSVC build, use the Rust MSVC toolchain, Visual Studio C++ Build Tools and the Windows SDK.

Start in an empty directory. Cargo expects all three checkouts side by side. If you already built Standalone, reuse its two 0.4.0 checkouts and clone only Desktop alongside them.

```sh
git clone --branch v0.4.0 https://github.com/elsewire/protocol.git
git clone --branch v0.4.0 https://github.com/elsewire/libelsewire.git
git clone --branch v0.5.0 https://github.com/elsewire/desktop.git
cd desktop
cargo test --locked --release
cargo run --locked --release
```

Direct text worked in both directions between each pair of an Android emulator, Ubuntu 26.04 under KVM with X11 and a Windows GNU build under Wine 10. The [Windows workflow](https://github.com/elsewire/desktop/actions/workflows/windows.yml) runs the MSVC tests, including headless UI interactions, builds the executable and checks startup with `--version`. Native Windows graphics and Wayland remain unverified.

## Send a first message

1. Choose **Open vault** with a new local passphrase of at least 10 characters. Keep it separate from your account password. There is no passphrase reset.
2. Select **Create account** and enter the server URL and a test email. For the default Standalone lab, use `http://127.0.0.1:18080` and get the code from [Mailpit](http://127.0.0.1:18025) on the host. Finish with a username, display name and password.
3. For an existing account, enter the server URL, instance (`elsewire.test` in the lab), email and password. Desktop signs a device challenge and prompts for an authenticator code if TOTP is enabled.
4. Use **Ctrl+K** to find another account by exact username. Check the recipient, then press **Enter** to send or **Shift+Enter** for a new line. Each message can contain up to 4,096 UTF-8 bytes.

Use the same server origin on every client. HTTP is allowed only on loopback. On another machine or VM, forward the gateway to the same local port over a private tunnel or use HTTPS. Keep Mailpit private.

The open chat checks for updates about every three seconds when idle. **Ctrl+R** refreshes immediately. Desktop saves outgoing text before sending. If a message stays **Pending** after reconnecting, use **Retry** to reuse its original request ID. **Delivered** confirms receipt by a client. It says nothing about whether someone read the message.

## Protect the local profile

The vault holds one account, including its session, device key when present, conversations and pending messages. Argon2id derives the encryption key from the passphrase. ChaCha20-Poly1305 protects the saved snapshot, up to 256 MiB. An unlocked process can read it, and an older valid snapshot can still be restored.

- **Lock** (Ctrl+L) keeps the saved state. A send already in progress can finish. After session expiry, sign in to the same account on the same origin and instance to recover pending messages.
- **Sign out and clear** removes local conversations and unsent messages. If the server cannot confirm revocation, the remote session may remain valid until expiry.
- Close all copies before backing up or restoring the whole profile. On Linux, look in `$XDG_DATA_HOME/elsewire` (default `~/.local/share/elsewire`). On Windows, look under `%LOCALAPPDATA%\Elsewire`. If saving fails, check free space and permissions before reopening the vault.

Send focused pull requests with the checks you ran. Include a regression test for changes to local persistence or message delivery.

[Report vulnerabilities privately](https://github.com/elsewire/.github/security/advisories/new). Keep credentials, vault files and message content out of public issues.

Code uses [Apache-2.0](LICENSE). Documentation uses [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). Elsewire branding is reserved.
