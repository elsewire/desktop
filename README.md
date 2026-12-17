# Elsewire Desktop

Send cloud messages or pair two logins for end-to-end encrypted text and [voice calls](#voice-calls) on Linux and Windows. This Rust client by **Zero HQ** uses the [self-hosted stack](https://github.com/elsewire/standalone/tree/v0.7.0). Use [Android](https://github.com/elsewire/android/tree/v0.7.0) for files, groups, channels, profile management, key files and passkeys.

**0.7.0 is a source preview.** Use disposable accounts on a private server. The operator can read cloud messages. No public binaries are included.

## Build and run

Use Git, Rust 1.100.1 with Cargo and `protoc` 3.21.12 on your PATH. You need a graphical session with OpenGL.

- **Linux x86_64** · Use a C toolchain, pkg-config and ALSA development headers (`libasound2-dev` on Ubuntu). On Ubuntu 26.04 with X11, check that `libxkbcommon-x11-0` is installed if the window fails to open.
- **Windows x64** · For the MSVC build, use the Rust MSVC toolchain, Visual Studio C++ Build Tools and the Windows SDK.

Start in an empty directory. Cargo expects all three checkouts side by side. If you already built Standalone, reuse its protocol and libelsewire 0.7.0 checkouts and clone only Desktop alongside them.

```sh
git clone --branch v0.7.0 https://github.com/elsewire/protocol.git
git clone --branch v0.7.0 https://github.com/elsewire/libelsewire.git
git clone --branch v0.7.0 https://github.com/elsewire/desktop.git
cd desktop
cargo test --locked --release
cargo run --locked --release
```

Linux tests exercised synthetic audio. Physical microphone and speaker quality remain unverified. The [Windows workflow](https://github.com/elsewire/desktop/actions/workflows/windows.yml) covers MSVC tests, a build and startup with `--version`. Interactive checks on native Windows and Wayland remain open.

## Send a first message

1. Choose **Open vault** with a new local passphrase of at least 10 characters. Keep it separate from your account password. There is no passphrase reset.
2. Select **Create account** and enter the server URL and a test email. For the default Standalone lab, use `http://127.0.0.1:18080` and get the code from [Mailpit](http://127.0.0.1:18025) on the host. Finish with a username, display name and password.
3. For an existing account, enter the server URL, instance (`elsewire.test` in the lab), email and password. Desktop signs a device challenge and prompts for an authenticator code if TOTP is enabled.
4. Use **Ctrl+K** to find another account by exact username. Check the recipient, then press **Enter** to send or **Shift+Enter** for a new line. Each message can contain up to 4,096 UTF-8 bytes.

Use the same server origin on every client. HTTP is allowed only on loopback. On another machine or VM, forward the gateway to the same local port over a private tunnel or use HTTPS. Keep Mailpit private.

The open chat checks for updates about every three seconds when idle. **Ctrl+R** refreshes immediately. Desktop saves outgoing text before sending. If a message stays **Pending** after reconnecting, use **Retry** to reuse its original request ID. In a cloud chat, **Delivered** confirms receipt by a client. It says nothing about whether someone read the message.

## Secret Chats

Use two trusted devices signed in to different accounts on the same 0.7.0 instance. On **each** device, follow these steps.

1. Find the exact username with **Ctrl+K**, open **Secret Chats** and choose **Create my device card**. Select **Copy my public card**.
2. Exchange the cards in person or through an independently authenticated channel. Paste the other card and check the account ID and full card with your contact. Never trust a card received only through this server. Confirm the check and choose **Pair this device**.
3. Look for **Verified device · End-to-end encrypted** before sending. Use **Retry** for pending messages. **Accepted** means the server acknowledged storage. Secret Chats have no delivery or read receipts.

**Start new chats as secret** is off by default. Existing cloud conversations still open normally. Use **Secret Chats** to reach the separate encrypted history for the same contact. A paired contact without cloud history still opens the encrypted chat after you turn the preference off.

Keys and history stay in this vault for one login, up to 30 days. Signing out, replacing the login, expiry or losing the vault ends access. To replace a pinned card, both sides need new sessions and a fresh exchange. The server sees account and mailbox IDs, request IDs, sizes and timing. This preview has no external security audit, forward secrecy, rollback protection or secure erasure guarantee.

## Voice calls

Keep the paired Secret Chat in focus on both devices. Choose **Call** on one and **Answer** or **Decline** on the other. Leaving the chat, switching focus, minimizing the window or locking the vault ends the call. There is no background ringing. Calls last up to 30 minutes.

- **Encrypted · Relay** is the default. To allow direct UDP, both sides must select **Voice contact for this session** before the call. This shares local IP addresses and ports with the paired peer. Clear the checkbox between calls to withdraw consent.
- **Encrypted · Direct** appears after an authenticated round trip. HTTPS requires reachable private IPv4 addresses with matching first three octets. The HTTP lab uses loopback. If direct proof lapses, audio returns to the relay. Both routes require a live server session.
- **Mute** releases the microphone and sends silence. Playback continues. **Unmute** reopens the microphone. Choose **Hang up** to finish.

The client uses the default input and output devices. Use headphones to limit echo. Audio is 8 kHz mono and can break up on slow links. If a device fails, check system permissions and defaults, then choose **Retry voice**.

## Protect the local profile

The vault holds one account, including its session, device key when present, conversations and pending messages. Argon2id derives the encryption key from the passphrase. ChaCha20-Poly1305 protects the saved snapshot, up to 256 MiB. An unlocked process can read it, and an older valid snapshot can still be restored.

- **Lock** (Ctrl+L) keeps the saved state. A send already in progress can finish. After session expiry, sign in to the same account on the same origin and instance to recover pending **cloud** messages.
- **Sign out and clear** removes local conversations and unsent messages. If the server cannot confirm revocation, the remote session may remain valid until expiry.
- Keep the vault on this device. Anyone who can unlock a copy can use the same session and chat keys. On Linux, look in `$XDG_DATA_HOME/elsewire` (default `~/.local/share/elsewire`). On Windows, look under `%LOCALAPPDATA%\Elsewire`. If saving fails, check free space and permissions before reopening the vault.

Send focused pull requests with the checks you ran. Include a regression test for changes to local persistence or message delivery.

[Report vulnerabilities privately](https://github.com/elsewire/.github/security/advisories/new). Keep credentials, vault files and message content out of public issues.

Code uses [Apache-2.0](LICENSE). Documentation uses [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). Elsewire branding is reserved.
