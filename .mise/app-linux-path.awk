# Prints PATH without conda's clangxx or mise's shims, so a Linux app build finds the system's clang and clang++.
# Flutter configures its Linux build with `CC=clang CXX=clang++` from PATH and then wants `clang` beside the real
# `clang++`. conda's builds against its own sysroot, which cannot link the system's GTK and WebKitGTK, and mise's
# shims would lead back to it; the system clang matches the libraries the bootstrap packages install. Inside a task
# every active tool's bin dir is already on PATH, so the shims add nothing there.
BEGIN {
  count = split(ENVIRON["PATH"], dirs, ":")
  for (i = 1; i <= count; i++) {
    if (dirs[i] ~ /\/conda-clangxx\// || dirs[i] ~ /\/mise\/shims\/?$/) {
      continue
    }
    path = path (path == "" ? "" : ":") dirs[i]
  }
  print path
}
