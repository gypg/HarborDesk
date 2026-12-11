cmake_minimum_required(VERSION 3.20)
project(HarborVisibleQA LANGUAGES CXX)
set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
add_compile_definitions(UNICODE _UNICODE NOMINMAX WIN32_LEAN_AND_MEAN _WIN32_WINNT=0x0a00)
add_compile_options(/utf-8 /Gy /bigobj)
add_executable(HarborPresentProbe probe.cpp)
target_link_libraries(HarborPresentProbe PRIVATE d3d11 dxgi dwmapi user32)
option(HARBOR_PROBE_ONLY "Build only the independent DWM observer for Rust-only visible checks" OFF)
if(HARBOR_PROBE_ONLY)
  return()
endif()
# PowerShell callers may supply an untyped -DLUME_NATIVE=F:\... rather than
# a CMake PATH cache entry. Normalize once, before constructing source lists.
file(TO_CMAKE_PATH "${LUME_NATIVE}" LUME_NATIVE)
if(NOT EXISTS "${LUME_NATIVE}/platform/windows/dock/dock_window.cpp")
  message(FATAL_ERROR "Pass -DLUME_NATIVE=<Lume 1.1.6 native-rebuild source directory>")
endif()
function(check_source name expected)
  file(READ "${LUME_NATIVE}/${name}" contents)
  string(REPLACE "\r\n" "\n" normalized "${contents}")
  string(SHA256 actual "${normalized}")
  if(NOT actual STREQUAL expected)
    message(FATAL_ERROR "Expected pinned Lume 1.1.6 source: ${name}")
  endif()
endfunction()
check_source(platform/windows/dock/dock_window.cpp 1ac155ebdeecc6f0ad7edd68c7816540469bc0dd938ada944bd53718542ae76b)
check_source(platform/windows/dock/frame_clock.h 2374681441a3fc46c494a9967e244cb34313266d6c6ddba8346a87faeec73c9e)
check_source(platform/windows/widget_ui/widget_canvas.cpp aeb7be176707c9af290899c39a69a2fb089f6d6140a5ac190594ed277daff394)
check_source(platform/windows/widget_ui/layered_surface.h 03c568c9170ba95f9c9efaec2544b326ace099299af01ea1cd46c14296f2fec0)
check_source(platform/windows/dock/dock_desktop_layer.cpp 9b002c20d1dc72b08d65866280cd908b40e8ebbb705e78c3bb2739f660eb86ed)
check_source(platform/windows/material/material_engine.cpp ee06f89046561817c47daafe118a8beca74c85caa6b56c3abea775ff5a6812f5)
# Link only the pinned upstream Dock and the code needed by that window. No shell/services.
set(upstream_sources
  core/dock/dock_model.cpp core/window/screen_fit.cpp core/organizer/organizer_model.cpp
  platform/windows/dock/dock_window.cpp platform/windows/dock/dock_desktop_layer.cpp
  platform/windows/dock/dock_sources.cpp
  platform/windows/widget_ui/widget_canvas.cpp platform/windows/rounded_window_surface.cpp
  platform/windows/organizer/organizer_drop_target.cpp platform/windows/organizer/organizer_text.cpp
  platform/windows/material/widget_material_runtime.cpp)
list(TRANSFORM upstream_sources PREPEND "${LUME_NATIVE}/")
add_executable(HarborLumeReference reference.cpp ${upstream_sources})
target_include_directories(HarborLumeReference PRIVATE "${LUME_NATIVE}")
target_link_libraries(HarborLumeReference PRIVATE d2d1 dwrite dwmapi windowscodecs gdiplus user32
  gdi32 comctl32 shcore shlwapi shell32 ole32 oleaut32 uuid msimg32 version normaliz propsys)
