# Building Elsewire Desktop 1.0.0

The application consists of the patched desktop executable and its sibling `elsewire-worker`. Both files must come from the same source revision and live in a directory you trust. Use an ordinary user account for all builds.

## Source and worker

Place this checkout in a directory called `desktop`. Alongside it, check out [protocol](https://github.com/elsewire/protocol/tree/v0.7.0) at `ebd07eb8606ab9606f0496d17c733fe61be84ce3` and [libelsewire](https://github.com/elsewire/libelsewire/tree/v0.7.0) at `450a8fa71e4646e934386d39cbc9061dbfd1d9bc`. Both are tagged `v0.7.0`.

Install Python 3.12 or newer, GNU patch, Git, Rust 1.100.1, Cargo and protoc 3.21.12. Linux also needs a C toolchain, pkg-config and ALSA development headers. On Windows use the Rust MSVC toolchain and Git for Windows with GNU patch. Use a short build path without spaces.

From `desktop`, run the following. Substitute `python3` for `python` on Linux if needed.

```sh
cargo test --locked --release
cargo build --locked --release
python prepare.py ../tdesktop
python packaging/check_source.py ../tdesktop
```

Preparation downloads [Telegram Desktop 7.5.3 with submodules](https://github.com/telegramdesktop/tdesktop/releases/download/v7.5.3/tdesktop-7.5.3-full.tar.gz) and verifies SHA-256 `f7bdd838062e48ffa977965d7c6582d3a345473fb2bf704d663a0b7ea3007435` before extraction. Use `--archive PATH` for an existing download. The output directory must be new. Preparation applies `native.patch` and `isolation.patch`, installs the C++ sources and icons and removes upstream API credential configuration. No Telegram developer registration or credentials are needed. Repeat preparation into a fresh directory after changes to the integration.

## Linux x86-64

Install Docker with BuildKit and Python Jinja2. The [upstream Linux build](https://github.com/telegramdesktop/tdesktop/blob/v7.5.3/docs/building-linux.md) compiles its own dependencies. Allow substantial disk, memory and build time. The following commands start in `desktop`, use three parallel jobs for the dependency build and disable debug dependency variants and LTO.

```sh
cd ../tdesktop
DEBUG= LTO= JOBS=3 ./Telegram/build/prepare/linux.sh
docker run --rm -u "$(id -u):$(id -g)" \
  -v "$PWD:/usr/src/tdesktop" tdesktop:centos_env \
  /usr/src/tdesktop/Telegram/build/docker/centos_env/build.sh \
  -DDESKTOP_APP_DISABLE_AUTOUPDATE=ON -DDESKTOP_APP_DISABLE_CRASH_REPORTS=ON
cd ../desktop
python3 package.py ../tdesktop/out/Release/Elsewire ../Elsewire
../Elsewire/Elsewire
```

The Rust worker uses the host C library and ALSA. Run in a graphical session with GTK 3 and a D-Bus session bus. On Ubuntu 26.04, install `libgtk-3-0t64` and `dbus-x11` if missing.

## Windows x64

Use Visual Studio 2026 with toolset 14.44 and Windows SDK 10.0.26100.0 as described in the [upstream Windows guide](https://github.com/telegramdesktop/tdesktop/blob/v7.5.3/docs/building-win.md). Initialize an x64 command prompt with `vcvars64.bat -vcvars_ver=14.44`. Start in `desktop` and use the prepared source tree.

```bat
cd ..
mkdir Libraries ThirdParty
call tdesktop\Telegram\build\prepare\win.bat
cd tdesktop\Telegram
call configure.bat x64 -DDESKTOP_APP_DISABLE_AUTOUPDATE=ON -DDESKTOP_APP_DISABLE_CRASH_REPORTS=ON
cmake --build ..\out --config Release --target Telegram
cd ..\..\desktop
python package.py ..\tdesktop\out\Release\Elsewire.exe ..\Elsewire
..\Elsewire\Elsewire.exe
```

## Verification and packaging

The [CI workflow](.github/workflows/desktop.yml) targets Linux and Windows. It builds and tests the worker, prepares the source and runs separate Qt checks. The [registration fixture](native/tests/registration.py) connects the sign-up form to the real worker and a loopback server. It checks recovery from a rejected code, successful sign-up, sync and logout. Building and exercising the full application remains a separate step.

The source check verifies the application display version and Windows file and product versions against Cargo. It compares notices and the integrated code with this checkout and flags direct Qt networking calls for review. It cannot detect every network path. To run the Qt network denial test locally, install Qt 6 development files and run these commands from `desktop`.

```sh
cmake -S packaging -B ../offline
cmake --build ../offline --config Release
ctest --test-dir ../offline -C Release --output-on-failure
```

For a full test use a disposable profile. Confirm the application starts without an existing account, rejects a missing worker and never imports a neighboring Telegram profile. Verify with a network monitor that the GUI does not contact Telegram. Only the worker should contact the selected Elsewire service. Test authentication, messaging between two accounts and a restart. The UI creates a temporary working directory per launch and removes it on normal exit. An abrupt exit may leave temporary files.

`package.py` stages a local build in a new directory. It supports `--worker PATH` for cross builds or nonstandard Cargo output directories. It does not publish binaries. For redistribution include the complete corresponding source, build scripts, dependency notices and applicable licenses with the build. Retain the exact source archive, these patches, native sources and worker dependency revisions. See [NOTICE.md](NOTICE.md).
