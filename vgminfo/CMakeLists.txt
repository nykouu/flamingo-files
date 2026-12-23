# SPDX-License-Identifier: GPL-3.0-or-later
# flamingo-vgminfo: VGMTrans's core (no Qt, no shell) and vgminfo.cpp.
# flamingo-vgmplay: mGBA's library and psflib, and vgmplay.cpp.
#
#   cmake -S vgminfo -B build/vgminfo -DCMAKE_BUILD_TYPE=Release
#   cmake --build build/vgminfo
#
# VGMTrans, mGBA and psflib are fetched at the commits vgmtrans.pin,
# mgba.pin and psflib.pin name (and VGMTrans's bundled fmt, spdlog, zlib and
# libchdr). Where the build has no network (the RPM), give their sources
# instead: -DFETCHCONTENT_SOURCE_DIR_VGMTRANS=…, _MGBA=…, _PSFLIB=…
# (packaging/vgminfo.sh does both)
cmake_minimum_required(VERSION 3.25)
project(flamingo-vgminfo LANGUAGES C CXX)

include(FetchContent)
foreach(dep vgmtrans mgba psflib)
  file(READ "${CMAKE_CURRENT_SOURCE_DIR}/${dep}.pin" pin)
  string(STRIP "${pin}" pin)
  string(TOUPPER "${dep}" DEP)
  set(${DEP}_PIN "${pin}")
endforeach()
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

# mGBA: its library alone (LIBMGBA_ONLY, as a part of another project), the
# Game Boy Advance core, nothing it would look for on the system
FetchContent_Declare(
  mgba
  GIT_REPOSITORY https://github.com/mgba-emu/mgba.git
  GIT_TAG ${MGBA_PIN}
  SOURCE_SUBDIR none)
FetchContent_Declare(
  psflib
  GIT_REPOSITORY https://github.com/kode54/psflib.git
  GIT_TAG ${PSFLIB_PIN}
  SOURCE_SUBDIR none)
FetchContent_MakeAvailable(mgba psflib)
set(LIBMGBA_ONLY ON CACHE BOOL "" FORCE)
set(M_CORE_GB OFF CACHE BOOL "" FORCE)
set(M_CORE_GBA ON CACHE BOOL "" FORCE)
foreach(opt USE_DEBUGGERS USE_EDITLINE USE_GDB_STUB USE_FFMPEG USE_ZLIB USE_MINIZIP USE_PNG USE_LIBZIP USE_SQLITE3 USE_ELF
            USE_LUA USE_LZMA USE_DISCORD_RPC ENABLE_SCRIPTING BUILD_SHARED)
  set(${opt} OFF CACHE BOOL "" FORCE)
endforeach()
set(BUILD_STATIC ON CACHE BOOL "" FORCE)
# (mGBA 0.10 asks for CMake 3.1's ways, which CMake 4 refuses unless told
# the oldest it may use; older CMakes ignore this)
set(CMAKE_POLICY_VERSION_MINIMUM 3.5)
add_subdirectory("${mgba_SOURCE_DIR}" "${mgba_BINARY_DIR}" EXCLUDE_FROM_ALL)
unset(CMAKE_POLICY_VERSION_MINIMUM)

add_library(flamingo-psflib STATIC "${psflib_SOURCE_DIR}/psflib.c" "${psflib_SOURCE_DIR}/psf2fs.c")
target_include_directories(flamingo-psflib PUBLIC "${psflib_SOURCE_DIR}")
# (VGMTrans's zlib: its own, or the system's)
target_link_libraries(flamingo-psflib PUBLIC ZLIB::ZLIB)

add_executable(flamingo-vgmplay vgmplay.cpp)
target_link_libraries(flamingo-vgmplay PRIVATE flamingo-psflib mgba)
target_compile_definitions(flamingo-vgmplay PRIVATE M_CORE_GBA BUILD_STATIC)
target_compile_features(flamingo-vgmplay PRIVATE cxx_std_17)

# (install.sh installs them, from packaging/vgminfo.sh's copies)
