# et-int-mise-vswhere

A Visual Studio installation for Flutter's Windows build, made of the portable MSVC toolchain the `msvc` env stages
and mise's CMake and Ninja, so the app builds on a Windows machine with no Visual Studio installed and no
administrator rights.

The app's Windows tasks run it, and nothing else needs to:

```bash
mise -E app run app-build-windows
mise -E app run app-run-windows
```

Run by hand, it takes the directory to lay the installation out in, the portable MSVC, the Flutter app, and the
command to run, which runs in the current directory. The MSVC must already be staged, and the command needs the `app`
and `msvc` envs' tools. Generate the app's Windows project first, as the tasks do, then run it from the app's directory:

```bash
mise -E app run app-platforms
cd app
vswhere="cargo run -q -p et-int-mise-vswhere --"
mise -E app,msvc exec -- $vswhere ../target/mise-vswhere ../target/msvc/msvc . flutter.bat build windows --debug
```

It copies itself into the layout as `vswhere.exe` and as the installation's `cmake.exe`, which then act by the name
they run under, records mise's CMake for that copy to hand over to, links the app's Windows plugins, and runs the
command with `ProgramFiles(x86)` naming the layout.
