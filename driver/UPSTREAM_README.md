# g27-ffb-driverless

[![build](https://github.com/gcampa/g27-ffb-driverless/actions/workflows/build.yml/badge.svg)](https://github.com/gcampa/g27-ffb-driverless/actions/workflows/build.yml)
[![license: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

Native 900° rotation and real force feedback for the **Logitech G27** on Windows 11 —
no kernel driver, no G HUB, no LGS, no admin rights.

## The problem

On modern Windows, a Logitech G27 plugged in without Logitech's official software
(G HUB doesn't even support the G27; Logitech Gaming Software is discontinued) is
recognized by the generic Microsoft HID driver as a **Driving Force EX**
(`VID_046D&PID_C294`): about 200° of rotation, combined throttle/brake, no clutch axis,
and — critically — **no force feedback**, even though the per-user registry keys that
describe the G27's FFB capabilities are still there, because the CLSID they point to
has no DLL registered behind it anymore.

The wheel *can* switch to its native personality (`PID_C29B`: 900°, separate pedals,
H-shifter buttons) with a specific HID command — that's what LGS used to send — and it
*can* have real force feedback again, via the same mechanism any third-party
force-feedback wheel uses on Windows: a **DirectInput effect driver**, a small COM DLL
that DirectInput loads in-process and calls into whenever a game wants to feel
something.

Nobody ships that DLL anymore for the G27. This project is one.

## What this is

A small, portable toolkit, **entirely user-mode**:

- **`g27ctl.exe`** — a CLI that talks to the wheel directly over HID (the protocol is
  the same one the Linux kernel's `hid-lg4ff` driver uses) to switch it to native mode,
  set the rotation range, drive the hardware auto-centering spring, and manage
  everything this project needs in the registry (`HKCU` only).
- **`g27ffb.dll`** — a DirectInput effect driver (`IDirectInputEffectDriver`, the same
  COM interface a real OEM driver implements) that translates DirectInput force
  feedback effects — constant force, ramp, periodic waveforms, envelopes, and the
  condition effects (spring / damper / inertia / friction, with real-time wheel
  position and velocity sensing) — into the 8-byte HID reports the G27 understands.

No kernel driver. No service. No scheduled task. No admin elevation. No touching
`HKLM`. No disabling Memory Integrity (HVCI) or the vulnerable-driver blocklist. The
DLL is loaded by DirectInput exactly the way a signed OEM driver would be, through the
standard `HKCU\Software\Classes` COM registration mechanism — the same trick every
"unofficial" force feedback driver for an orphaned wheel uses.

## Features

- Switches the G27 to native mode (900° rotation, separate pedals, H-shifter buttons)
  with a single command, and restores it automatically at every boot/reconnect via a
  one-click launcher.
- Adjustable rotation range (40°–900°) and hardware auto-center strength.
- Full DirectInput force feedback effect support: Constant Force, Ramp, Square, Sine,
  Triangle, Sawtooth Up/Down, Spring, Damper, Inertia, Friction — with envelopes,
  looping, pausing, and a real-time wheel position/velocity/acceleration reader for the
  condition effects.
- Configurable master gain, force invert, and file logging.
- Fully reversible: `unregister` restores the registry to its exact original state
  (verified byte-for-byte against a backup).
- No third-party runtime dependencies — builds with [Zig](https://ziglang.org) acting
  as a portable C compiler, downloaded once into `tools\` with SHA-256 verification.

## How it works

```
                 ┌─────────────┐   HID reports (8 bytes)   ┌──────────┐
   g27ctl.exe ──▶│  G27 wheel  │◀──────────────────────────│ g27ffb.dll│
  (CLI, setup)    └─────────────┘                            └────┬─────┘
                                                                   │ IDirectInputEffectDriver
                                                          (COM, in-process)
                                                                   │
                                                             ┌─────▼──────┐
                                                             │ DirectInput│
                                                             └─────▲──────┘
                                                                   │ CreateEffect / Start / SetParameters
                                                             ┌─────┴──────┐
                                                             │  the game  │
                                                             │ (AC, ACC…) │
                                                             └────────────┘
```

1. `g27ctl.exe native` sends the mode-switch HID command; the wheel re-enumerates as
   `PID_C29B` (900°) instead of the `PID_C294` compatibility identity.
2. `g27ctl.exe register` registers `g27ffb.dll` under
   `HKCU\Software\Classes\CLSID\{...}` and points the G27's OEM force-feedback registry
   key at that CLSID.
3. When a game acquires the device with `DIEDFL_FORCEFEEDBACK`, DirectInput loads the
   DLL in-process and calls its `DeviceID` method — that's when the driver opens the
   HID handle and starts its own threads: a **mixer thread** (2 ms tick) that sums all
   active effects and writes force commands to the wheel, and a **reader thread** that
   continuously reads the wheel's own position for the condition effects.
4. Effect parameters arrive via `DownloadEffect` / `SetParameters`, exactly like they
   would for a real hardware wheel — the game has no idea this isn't Logitech's own
   driver.

## Requirements

- Windows 11 with PowerShell 7+.
- A Logitech G27 connected over USB.
- No pre-installed compiler: `build.ps1` downloads and uses
  [Zig](https://ziglang.org) as a portable C compiler on first run.

## Build

```powershell
pwsh -File build.ps1
```

This downloads Zig 0.16.0 into `tools\` (verifying its SHA-256 hash), caches it there,
and compiles `bin\g27ctl.exe`, `bin\g27ffb.dll`, and `bin\fftest.exe` (a standalone
DirectInput test harness, see below). Subsequent builds reuse the cached toolchain and
are fast. Pass `-Target g27ctl|g27ffb|fftest|all` to build a single component (default:
`all`).

## Daily usage

1. Power on / plug in the G27 (it runs its calibration sweep).
2. Double-click **`g27-native.cmd`** — switches the wheel to native mode at 900° and
   prints the result.
3. Launch your game.

> **Important:** the wheel reverts to compatibility mode every time it's powered off or
> physically unplugged/replugged. If a game is started *before* `g27-native.cmd`, it
> will see the `PID_C294` identity with no force feedback — close the game, rerun
> `g27-native.cmd`, then relaunch it. There's no auto-run hook by design; you're always
> in control of what runs at startup.

## CLI reference

```
g27ctl status                    device info, FFB registration state and DLL path,
                                 config, HVCI status. Repairs a stale DLL path.
g27ctl native [--range N]        switch to native mode (default 900°) and set the range
g27ctl range N                   set the rotation range (40..900), requires native mode
g27ctl autocenter P|off          hardware auto-center spring at P% (0..100), or off
g27ctl autocenter-raw C K        diagnostic: set the spring's two protocol fields directly
                                 (coefficient 0..7, clip 0..255), bypassing the P% curve
g27ctl test-ffb                  manual test: two opposite-direction force pulses
g27ctl register                  register g27ffb.dll as the DirectInput FFB driver (HKCU)
g27ctl unregister [--purge]      undo registration; --purge also wipes g27tool config
g27ctl log 0|1|2                 driver log level (0=off, 1=events, 2=verbose mixer trace)
g27ctl invert on|off             flip the sign of the force sent to the wheel
g27ctl gain 0..100               master gain of the FFB driver, as a percentage
g27ctl list                      list detected G27 devices (diagnostics)
```

`bin\fftest.exe list|const|sine|spring|damper|all` drives the registered effect driver
directly through DirectInput (bypassing any game) — useful to sanity-check the whole
pipeline after a rebuild.

## Registration / removal

`register` backs up the original FFB CLSID (if any) to
`HKCU\Software\g27tool\OrigClsid_C29B` the first time it runs, creates
`HKCU\Software\Classes\CLSID\{...}` pointing at `bin\g27ffb.dll`, and wires it into the
G27's native-mode OEM key. `unregister` restores the original CLSID and deletes the
key it created; `--purge` also removes the entire `HKCU\Software\g27tool` config tree.

If the key had **no** `CLSID` value before you registered — a wheel that never had an FFB
driver recorded at all — that's noted too, and `unregister` then *removes* the value
rather than restoring one, which is what "original state" means in that case.

Both are **verified reversible**: exporting the relevant registry key before and after
an `unregister` and diffing the two `.reg` files shows zero differences.

## Recommended in-game settings

**Assetto Corsa** (Options → Controls): `LOCK` 900, `FF_GAIN` 1.0, `MIN_FF` 0.05–0.10.
Adjust the driver's own master gain with `g27ctl gain`.

**Assetto Corsa Competizione** (Options → Controls): Steer lock 900, linearity 1.0,
gain 70–85%, minimum force 0–5%.

**Project CARS 2**: untested by the original author (not installed at the time this
project was built) — same setup procedure should apply; contributions/reports welcome.

If the wheel **pushes toward the lock stops instead of centering** (unstable feel),
the force sign needs flipping for your setup: `g27ctl invert on` (or `off` if it was
already on), then restart the game session. `Invert` is a global driver setting, not
per-game.

## Troubleshooting

If a game shows no force feedback after `g27ctl register`:

0. Run `g27ctl status` first — it answers most of what follows in one shot. It prints the
   wheel's current mode, the driver's own CLSID, the CLSID actually recorded in the G27's
   `OEMForceFeedback` key, **the path of the registered DLL and whether it still exists**,
   your config values, and HVCI state. Two things to look for:
   - If the two CLSIDs differ, rerun `g27ctl register`.
   - If the registered DLL is flagged `<-- MISSING`, the registration points somewhere
     the DLL isn't and no game will get force feedback. You shouldn't normally see this:
     `status` and `native` repair a stale path automatically (see below), so it only
     persists if the DLL genuinely isn't next to `g27ctl.exe` — rebuild, or rerun
     `g27ctl register` from wherever you keep the project.
1. `Get-ItemProperty 'Registry::HKEY_CLASSES_ROOT\CLSID\{CLSID}\InProcServer32'` should
   show the path to `bin\g27ffb.dll` (take the exact CLSID from `g27ctl status`).
2. The `CLSID` value under the G27's native-mode `OEMForceFeedback` key (the "OEM key
   CLSID" line in `g27ctl status`) must match the driver's.
3. Check the DLL exports (PowerShell):
   ```powershell
   $h = [Runtime.InteropServices.NativeLibrary]::Load("$PWD\bin\g27ffb.dll")
   [Runtime.InteropServices.NativeLibrary]::TryGetExport($h, 'DllGetClassObject', [ref][IntPtr]::Zero)
   [Runtime.InteropServices.NativeLibrary]::TryGetExport($h, 'DllCanUnloadNow', [ref][IntPtr]::Zero)
   ```
4. Make sure the DLL is x64 (the `build.ps1` output always is — `x86_64-windows-gnu`).
5. Turn on logging (`g27ctl log 1`, or `2` for a verbose per-tick mixer trace) and check
   `%LOCALAPPDATA%\g27tool\g27ffb.log`: you should see `DeviceID begin` with the native
   G27's device path, followed by `Download` lines whose `mag` value actually changes
   as you play.
6. `CreateEffect` returning HRESULT `0x80040154` ("class not registered") points back
   at steps 1–2.
7. If the game was launched before `g27-native.cmd` / `g27ctl native`, close it, rerun
   `g27ctl native`, and relaunch it.
8. Force present but pushing the wrong way? See "Recommended in-game settings" above.

### Hardware gotchas worth knowing before you touch this code

Three things that cost real debugging time, and that nothing but a wheel on the desk
would have revealed — if you are porting this to another Logitech wheel, expect to meet
all three:

**The wheel latches the auto-center parameters while the spring is enabled.** Sending a
new `0xFE 0x0D` parameter report to an already-enabled spring is accepted and silently
ignored: the strength simply never changes, which reads exactly like "my percentage
mapping does nothing". You have to disable the spring (`0xF5`) *first*, then set the new
parameters, then re-enable. `g27_autocenter_apply()` in `src\common\g27hid.c` owns that
sequence for precisely this reason — call it rather than sending the reports yourself.

**The wheel only sends input reports when something changes.** A stationary wheel sends
nothing at all, so a driver that learns the position only from the report stream has no
position until the player first moves. Worse, a zero-initialised raw value is not
"unknown" — `0` is a perfectly valid reading meaning *full left lock*, so a spring effect
started in that window commands full force the wrong way. The reader thread seeds itself
with `HidD_GetInputReport` (which asks for current state instead of waiting for a change)
and the mixer contributes no condition force until a real sample exists.

**The COM registration stores an absolute path, and that must not become the user's
problem.** `InProcServer32` has to name the DLL by absolute path — COM gives you no
choice. Left naive, that means renaming or moving the project directory silently kills
force feedback in every game while the registry still looks perfect: `CoCreateInstance`
fails with a bare `0x8007007E` (module not found), which surfaces through DirectInput as
`E_NOTIMPL` on `CreateEffect` and resembles nothing at all. Rather than documenting a rule
about not moving the folder, `g27ctl status` and `g27ctl native` call
`g27reg_ensure_current()`, which re-points an existing registration at the DLL beside the
running executable. Move the project wherever you like; the next command fixes it and says
so. Note the deliberate limit: it only ever repairs a registration that already exists,
and never creates one, so running any command still can't register the driver behind a
user's back.

### A real bug found (and fixed) along the way

Worth documenting for anyone poking at `src\g27ffb\effects.c`: `DownloadEffect` gets
called by games at very high frequency to update just an effect's magnitude
(`IDirectInputEffect::SetParameters` without the `DIEP_START` flag — which a physics-
based sim can call hundreds of times per second). An earlier version of this driver
`memset`-cleared the *entire* effect struct on every such call, including its
`playing` flag — so the effect would start correctly once, then go silent forever the
very next time its parameters were updated, despite receiving perfectly valid
magnitude values the whole time. Fixed by only resetting runtime state (`playing`,
`startQpc`, …) when an effect slot is genuinely new, not on every parameter update of
an already-running effect. If you ever see a driver silently swallow all force after a
game's very first frame or two, this is the class of bug to look for.

## Uninstall

```powershell
bin\g27ctl.exe unregister --purge
```

Then just delete the project folder. Nothing else was ever installed — no driver,
service, or scheduled task to clean up.

## Trust & safety

- No kernel driver, ever.
- No admin/elevation required at any point.
- Never writes to `HKLM` — only `HKCU`.
- Never touches Memory Integrity (HVCI), the vulnerable-driver blocklist, or driver
  signature enforcement.
- No services, scheduled tasks, or startup entries.
- The FFB DLL is loaded in-process by DirectInput through the standard COM mechanism —
  identical to how a signed OEM driver is loaded.
- Fully and verifiably reversible (see "Registration / removal" above).

Read `src\g27ffb\g27ffb.c` and `src\g27ctl\g27reg.c` yourself — it's a few hundred
lines of C, not a black box.

## Project structure

```
build.ps1               build script (downloads/uses Zig, no other toolchain needed)
g27-native.cmd          double-click launcher: switch to native mode
src\common\             shared code: HID I/O, registry config, protocol constants, logging
src\g27ctl\             the CLI (status/native/range/autocenter/register/…)
src\g27ffb\             the DirectInput effect driver (the COM DLL) + its export list
tests\fftest.c          standalone DirectInput test harness
.github\workflows\      CI: builds on windows-latest, fails on any compiler warning
tools\, bin\, backup\   build toolchain cache, build output, registry backups (gitignored)
```

## Tested on

Windows 11 25H2, Logitech G27, Assetto Corsa, Assetto Corsa Competizione. Should work
on any Windows 11 build with the same USB HID stack; other DirectInput-based sims that
use the standard OEM force-feedback mechanism should work the same way ACC does. Not
tested on Windows 10, though nothing here is Windows-11-specific.

## Contributing and feedback

Issues and PRs are welcome, and **you don't need to write any C to help** — the single
most useful contribution is a report from hardware and games I don't have:

- **[Compatibility report](../../issues/new?template=compatibility_report.yml)** — did it
  work with a sim that isn't in "Tested on"? Project CARS 2, rFactor 2, Automobilista 2,
  RBR, iRacing's DirectInput mode, Dirt Rally, LFS are all unknown territory. **A "doesn't
  work" report is just as valuable as a success** — it's data, not a complaint. Windows 10
  results are wanted too.
- **[Bug report](../../issues/new?template=bug_report.yml)** — the template asks for the
  three things that make a report fixable: `g27ctl status` output, a `g27ctl log 2` log,
  and whether `fftest.exe all` behaves the same way as the game.
- **Questions and ideas** — a blank issue is fine.
- **Security issues** — please report privately; see [SECURITY.md](SECURITY.md), which
  also spells out in plain terms what this software actually does to your system.

Adapting the same approach to a different orphaned Logitech wheel is very welcome (the
G25 uses a near-identical protocol per `hid-lg4ff`; the ID checks in
`src\common\g27ids.h` would need adjusting).

Before opening a PR, please read **[CONTRIBUTING.md](CONTRIBUTING.md)** — it covers the
build, how to test something that's mostly hardware I/O, the design constraints that keep
this safe to run (user-mode only, no elevation, `HKCU` only, exactly reversible), and the
licensing rule about not importing GPL code into an MIT project.

Participation is covered by the [Code of Conduct](CODE_OF_CONDUCT.md).

## Acknowledgments

- The Linux kernel's [`hid-lg4ff`](https://github.com/torvalds/linux/blob/master/drivers/hid/hid-lg4ff.c)
  driver (© 2010 Simon Wood, GPL-2.0-or-later), whose reverse-engineered HID protocol
  documentation made the wheel-control side of this project possible. What this project
  takes from it is **protocol facts** — report IDs, command byte sequences, field layouts
  and value ranges — not code: `hid-lg4ff` is GPL-2.0 and this project is MIT, so no
  implementation is carried across. In particular the auto-center curve in
  `src/common/g27hid.c` is an independently written linear mapping, not the kernel's
  de-linearized one; it's documented as such in the source. If you contribute here,
  please keep that line intact — see
  [CONTRIBUTING.md](CONTRIBUTING.md#licensing-of-contributions).
- The [mingw-w64](https://www.mingw-w64.org/) project, whose DirectInput/COM headers
  (bundled with Zig) made it possible to implement a DirectInput effect driver in
  plain C without the Windows SDK or Visual Studio.

## License

MIT — see [`LICENSE`](LICENSE).

## Disclaimer

Provided as-is, with no warranty. This project sends direct HID output reports to your
wheel's hardware; while the commands are drawn straight from the reference protocol
documentation and have been tested extensively on real hardware, you're using it at
your own risk. It does not install any driver, so worst case is a misbehaving force
feedback effect (fixable by unplugging the wheel) or an incorrectly-registered
registry key (fixable with `unregister`) — not a system-level failure.
