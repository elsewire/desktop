# Elsewire Desktop

Elsewire Desktop by **Zero HQ** connects a native Linux and Windows interface to a [self-hosted Elsewire instance](https://github.com/elsewire/standalone/tree/v0.9.0). Version 0.9.0 uses a modified [Telegram Desktop 7.5.3](https://github.com/telegramdesktop/tdesktop/releases/tag/v7.5.3) application. A separate Rust worker handles the encrypted vault, authentication, messages and audio. Elsewire is independent of Telegram and uses its own accounts and services.

**Source preview.** Use disposable profiles and synthetic accounts. There are no public binaries. The Linux worker exchanged text with a bot and sent a message to Android in the 0.9.0 lab. The full Linux interface last completed a bot round trip on 0.8.0. The full Windows application and physical audio remain unverified.

## Build and run

Start in a new directory. Reuse matching protocol and libelsewire checkouts if you already built Standalone.

```sh
git clone --branch v0.7.0 https://github.com/elsewire/protocol.git
git clone --branch v0.7.0 https://github.com/elsewire/libelsewire.git
git clone --branch v0.9.0 https://github.com/elsewire/desktop.git
cd desktop
```

Follow [Building Elsewire Desktop](BUILDING.md) to prepare the pinned source archive, apply the patches, build both executables and stage them together. Cargo builds only `elsewire-worker`. If the application cannot start the worker, check that both executables are from the same revision and share a trusted directory.

The integration disables upstream networking, updates and crash reports. These controls have no OS sandbox. Some upstream controls still have no Elsewire implementation. Use [Android](https://github.com/elsewire/android/tree/v0.7.0) for files, groups, channels, profile management, key files and passkeys.

## Send a first message

1. Choose **Open vault** with a local passphrase of at least 10 characters, separate from your account password. There is no passphrase reset.
2. Select **Create an account**. Enter the server URL and a test email, then choose **Send email code**. In the default lab use `http://127.0.0.1:18080` and retrieve the code from [Mailpit](http://127.0.0.1:18025) on the host. Finish with a username, display name and password.
3. To sign in again, enter the URL, instance (`elsewire.test` in the lab), email and password. Enter your authenticator code if prompted.
4. Type the exact `@username` in Search and press Enter. Check the recipient and chat type before sending. Text allows up to 4,096 UTF-8 bytes. The instance operator can read cloud messages.

Use the same server origin on all clients. HTTP works only on loopback. On another machine or VM, forward the gateway over a private tunnel to the same loopback port or use HTTPS. Keep Mailpit private.

Open the main menu or conversation menu for Elsewire controls. If a message stays pending, select its request ID and choose **Retry pending message** to reuse the original ID. The worker checks up to two pages of cloud events first. If it is still catching up, wait for sync and try again. A delayed acknowledgement can settle the message without a second send. An unavailable Secret Chat inbox no longer blocks this retry.

Cloud delivery confirms receipt by a client. It cannot establish that the recipient read the message. Times marked **local** show when the app observed a message.

## Secret Chats

Use two trusted devices with different accounts on one instance. On **each** device, find the other account and open the controls.

1. Choose **Create my device card**, then **Copy my public card**. Exchange cards in person or over an independently authenticated channel. Never trust a card received only through the server.
2. Paste the other card and verify the full card and account ID with your contact. Confirm the check and choose **Pair verified device**.
3. Look for **End-to-end encrypted · Verified device** before sending. Use **Open Secret Chat** or **Open cloud chat** to switch between separate histories. Secret Chat acceptance confirms server storage only. There are no delivery or read receipts.

Cloud is the default. **Prefer Secret Chats for new contacts** leaves existing cloud conversations in place. Keys and encrypted history stay in the local vault for one login, up to 30 days. Logout, expiry, replacement of the login or loss of the vault ends access. Replacing a pinned card requires fresh sessions and another exchange.

The server sees account and mailbox IDs, request IDs, sizes and timing. This preview has no external security audit, forward secrecy, rollback protection or secure erasure guarantee.

## Voice calls

Keep the paired Secret Chat in focus on both devices. In the controls, choose **Listen for calls** on both sides, then **Call** on one and **Answer** on the other. **Mute** releases the microphone while playback continues. Choose **End call and stop listening** to finish. Switching conversations, hiding the app, losing focus or locking ends the call.

Encrypted audio uses the relay by default. If both sides select **Allow direct calls** before listening, each discloses its local IP address and port to the peer. Direct UDP needs compatible private IPv4 addresses with matching first three octets over HTTPS. The HTTP lab uses loopback. Loss of direct connectivity returns audio to the relay. Both routes require a live server session.

Use headphones and check default audio devices and permissions. Calls last up to 30 minutes. Slow requests can interrupt the 8 kHz mono stream. If the listener stops, choose **Listen for calls** again.

## Protect the local profile

The vault holds one account, including its session, device key when present, conversations and pending messages. Argon2id derives the encryption key. ChaCha20-Poly1305 protects the saved snapshot up to 256 MiB. The vault format and location are unchanged since 0.7.0. Close the old application before opening an existing profile. Very large histories may show only recent and pending messages.

- **Lock** (Ctrl+L) keeps the saved state. An in-flight send can finish. After session expiry, sign in to the same account on the same origin and instance to recover pending cloud messages.
- **Sign out and clear** removes local conversations and unsent messages. If the server cannot confirm revocation, the remote session may remain valid until expiry.
- Keep the vault on this device. Anyone who can unlock a copy can use the same session and chat keys. On Linux, look in `$XDG_DATA_HOME/elsewire` (default `~/.local/share/elsewire`). On Windows, look under `%LOCALAPPDATA%\Elsewire`.

If the worker cannot confirm a save, check free space and permissions, unlock again and inspect pending messages before retrying. The file may already have been replaced. A record over 256 MiB after JSON escaping is rejected before replacement.

### Worker checks in 0.9.0

On Linux x86-64, workers from 0.8.0 and 0.9.0 each opened an encrypted profile written by the other version without changing the file. With 16,384 synthetic messages of 4,096 bytes each, median peak memory during unlock fell from 354 to 287 MiB across three fresh processes per build. The worker now releases the decrypted record before constructing the view. Saving counts the encoded bytes first and encrypts one buffer in place. The worker still keeps the account and display history in memory and saves the full snapshot.

## Contributing and licensing

Send focused pull requests with the checks you ran. Include a regression test for changes to local persistence or message delivery. [Report vulnerabilities privately](https://github.com/elsewire/.github/security/advisories/new). Keep credentials, vault files and messages out of public issues.

The modified application and patches use [GPL-3.0-or-later](LICENSE). The separate Rust worker uses [Apache-2.0](LICENSE-APACHE). See [NOTICE.md](NOTICE.md) and [LEGAL](LEGAL) for upstream credits, permissions and third-party notices. Documentation uses [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/). Elsewire branding is reserved.
