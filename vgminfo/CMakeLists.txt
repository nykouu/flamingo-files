# SPDX-License-Identifier: GPL-3.0-or-later
# flamingo-vgminfo: VGMTrans's core (no Qt, no shell) and vgminfo.cpp.
#
#   cmake -S vgminfo -B build/vgminfo -DCMAKE_BUILD_TYPE=Release
#   cmake --build build/vgminfo
#
# VGMTrans is fetched at the commit vgmtrans.pin names (and its bundled
# fmt, spdlog, zlib and libchdr). Where the build has no network (the RPM),
# give its source instead: -DFETCHCONTENT_SOURCE_DIR_VGMTRANS=/path/to/it
# (packaging/vgminfo.sh does both)
cmake_minimum_required(VERSION 3.25)
project(flamingo-vgminfo LANGUAGES C CXX)

include(FetchContent)
file(READ "${CMAKE_CURRENT_SOURCE_DIR}/vgmtrans.pin" VGMTRANS_PIN)
string(STRIP "${VGMTRANS_PIN}" VGMTRANS_PIN)
FetchContent_Declare(
  vgmtrans
  GIT_REPOSITORY https://github.com/vgmtrans/vgmtrans.git
  GIT_TAG ${VGMTRANS_PIN}
  GIT_SUBMODULES lib/fmt lib/spdlog lib/zlib lib/libchdr
  GIT_SHALLOW FALSE
  # (fetched only: added below, once its cmake/ folder is on the path; it
  # looks for it under CMAKE_SOURCE_DIR, which is this folder here)
  SOURCE_SUBDIR none)
set(ENABLE_UI_QT OFF CACHE BOOL "" FORCE)
set(ENABLE_SHELL OFF CACHE BOOL "" FORCE)
FetchContent_MakeAvailable(vgmtrans)
list(APPEND CMAKE_MODULE_PATH "${vgmtrans_SOURCE_DIR}/cmake")
add_subdirectory("${vgmtrans_SOURCE_DIR}" "${vgmtrans_BINARY_DIR}" EXCLUDE_FROM_ALL)

add_executable(flamingo-vgminfo vgminfo.cpp)
target_link_libraries(flamingo-vgminfo PRIVATE vgmtranscore)
target_include_directories(flamingo-vgminfo PRIVATE "${vgmtrans_BINARY_DIR}/src")
target_compile_features(flamingo-vgminfo PRIVATE cxx_std_20)
# (install.sh installs it, from packaging/vgminfo.sh's copy)
