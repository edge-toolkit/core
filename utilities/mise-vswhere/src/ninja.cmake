# What CMake's Visual Studio generator does for a Flutter Windows build that Ninja has to be told.
# The CMake stand-in loads this file at the first project(). It redefines two commands, and CMake keeps each original
# as the same name with a leading underscore, and it installs the debug C runtime.

# Flutter's Windows plugins link a NuGet package's `build/native/*.targets` file, which only the Visual Studio
# generators read; any other generator hands the file to the linker. Each such file is dropped here, and what its
# package adds is applied instead. A package with no entry fails the configure, naming the file, rather than linking
# without it.
#
# A plugin may fetch its packages as it builds, through a custom target of its own, so none of a package's files exist
# yet when the build is configured. Ninja stops at a file nothing claims to make, so a package library is linked by
# name from its directory rather than by path, and the plugin builds after its directory's custom targets.
function(target_link_libraries target)
  set(kept)
  foreach(item IN LISTS ARGN)
    if(NOT item MATCHES "[.]targets$")
      list(APPEND kept "${item}")
      continue()
    endif()
    get_property(siblings DIRECTORY PROPERTY BUILDSYSTEM_TARGETS)
    foreach(sibling IN LISTS siblings)
      get_target_property(type ${sibling} TYPE)
      if(type STREQUAL "UTILITY")
        add_dependencies(${target} ${sibling})
      endif()
    endforeach()
    cmake_path(GET item PARENT_PATH native)
    if(item MATCHES "Microsoft[.]Web[.]WebView2")
      # The headers, and the loader linked in statically, so no WebView2Loader.dll has to ship beside the app.
      target_include_directories(${target} PRIVATE "${native}/include")
      target_link_directories(${target} PRIVATE "${native}/x64")
      _target_link_libraries(${target} PRIVATE WebView2LoaderStatic.lib)
    elseif(item MATCHES "Microsoft[.]Windows[.]ImplementationLibrary")
      # Its headers sit at the package's root, two levels above its targets.
      target_include_directories(${target} PRIVATE "${native}/../../include")
    elseif(item MATCHES "Microsoft[.]Windows[.]CppWinRT")
      # The Windows SDK carries the C++/WinRT projection headers the package would generate.
      _target_link_libraries(${target} PRIVATE WindowsApp.lib)
    else()
      message(FATAL_ERROR "No equivalent for the MSBuild targets ${item} outside Visual Studio")
    endif()
  endforeach()
  _target_link_libraries(${target} ${kept})
endfunction()

# Flutter's template copies the engine into the project with one command whose outputs name flutter_windows.dll but not
# the import library beside it, which every plugin links. Visual Studio orders the build by target and never asks what
# makes the file; Ninja asks, and stops with
#
#     ninja: error: '.../flutter/ephemeral/flutter_windows.dll.lib', needed by
#     'plugins/fullscreen_window/Debug/fullscreen_window_plugin.lib', missing and no known rule to make it
#
# so the import library is declared a byproduct of that command. Only the command's own outputs are looked at, which
# run from OUTPUT to the next keyword; a command that merely copies the engine somewhere is left as it is.
function(add_custom_command)
  set(byproducts)
  if(ARGV0 STREQUAL "OUTPUT")
    foreach(item IN LISTS ARGN)
      if(item MATCHES "^(COMMAND|MAIN_DEPENDENCY|DEPENDS|BYPRODUCTS|WORKING_DIRECTORY|COMMENT|VERBATIM|APPEND)$")
        break()
      elseif(item MATCHES "/flutter_windows[.]dll$")
        list(APPEND byproducts "${item}.lib")
      endif()
    endforeach()
  endif()
  if(byproducts)
    _add_custom_command(${ARGN} BYPRODUCTS ${byproducts})
  else()
    _add_custom_command(${ARGN})
  endif()
endfunction()

# A Debug build links the debug C runtime, which only a Visual Studio install puts on a machine, so the app stops before
# its window opens wherever that is missing. The portable toolchain carries the runtime beside cl and the Windows SDK's
# rc, and a Debug build installs it beside the app, once the project has said where its bundle is.
function(install_debug_runtime)
  cmake_path(GET CMAKE_CXX_COMPILER PARENT_PATH tools)
  cmake_path(GET CMAKE_RC_COMPILER PARENT_PATH sdk)
  set(runtime "${tools}/msvcp140d.dll" "${tools}/vcruntime140d.dll" "${tools}/vcruntime140_1d.dll")
  list(APPEND runtime "${sdk}/ucrt/ucrtbased.dll")
  foreach(file IN LISTS runtime)
    if(NOT EXISTS "${file}")
      message(FATAL_ERROR "No debug C runtime at ${file}")
    endif()
  endforeach()
  install(FILES ${runtime} DESTINATION "${CMAKE_INSTALL_PREFIX}" CONFIGURATIONS Debug COMPONENT Runtime)
endfunction()
cmake_language(DEFER CALL install_debug_runtime)
