# SPDX-License-Identifier: GPL-3.0-or-later
# Derives the firmware version from `git describe` and writes it into the build directory:
#   Version.h          the version for the sources
#   mupp-version.txt   the version for the image file names (cmake/ImageSize.cmake, cmake/CombinedImage.cmake)
#   mupp-build.json    from mupp-build.json.in, when CMakeLists.txt made that file
# CMakeLists.txt includes this file, and the target mupp-version runs it as a script on each build, in the
# build directory. A file with the same content keeps its time stamp, so an unchanged version compiles nothing.
# A tag vMAJOR.MINOR.BUILD gives the version numbers. Without such a tag (for example before the first
# release) the version is 0.0.0 and the describe output is the build revision.
if (CMAKE_SCRIPT_MODE_FILE)
    cmake_minimum_required(VERSION 3.20)
    # The configure run already showed the errors of git
    set(_mupp_git_error ERROR_QUIET)
else ()
    set(_mupp_git_error "")
endif ()

find_package(Git QUIET)

execute_process(COMMAND ${GIT_EXECUTABLE} describe --tags --dirty --always
        WORKING_DIRECTORY ${CMAKE_CURRENT_LIST_DIR}/..
        OUTPUT_STRIP_TRAILING_WHITESPACE
        OUTPUT_VARIABLE FIRMWARE_VERSION
        ${_mupp_git_error})

if (NOT FIRMWARE_VERSION)
    set(FIRMWARE_VERSION "unknown")
endif ()

if (FIRMWARE_VERSION MATCHES "^v([0-9]+)\\.([0-9]+)\\.([0-9]+)(-(.+))?$")
    set(VERSION_MAJOR ${CMAKE_MATCH_1})
    set(VERSION_MINOR ${CMAKE_MATCH_2})
    set(VERSION_BUILD ${CMAKE_MATCH_3})
    set(VERSION_BUILDREV "${CMAKE_MATCH_5}")
else ()
    set(VERSION_MAJOR 0)
    set(VERSION_MINOR 0)
    set(VERSION_BUILD 0)
    set(VERSION_BUILDREV "${FIRMWARE_VERSION}")
endif ()

if (VERSION_BUILDREV)
    set(VERSION_HAVE_BUILDREV "true")
else ()
    set(VERSION_HAVE_BUILDREV "false")
endif ()

configure_file(${CMAKE_CURRENT_LIST_DIR}/../Version.h.in ${CMAKE_CURRENT_BINARY_DIR}/Version.h)
file(WRITE ${CMAKE_CURRENT_BINARY_DIR}/mupp-version.txt "${FIRMWARE_VERSION}")
if (EXISTS ${CMAKE_CURRENT_BINARY_DIR}/mupp-build.json.in)
    configure_file(${CMAKE_CURRENT_BINARY_DIR}/mupp-build.json.in ${CMAKE_CURRENT_BINARY_DIR}/mupp-build.json @ONLY)
endif ()

# Adds the target mupp-version. Each target that compiles Version.h must depend on it.
function(mupp_add_version_target)
    # BYPRODUCTS: without it, ninja sees a new Version.h only in the next build
    add_custom_target(mupp-version
            COMMAND ${CMAKE_COMMAND} -DGIT_EXECUTABLE=${GIT_EXECUTABLE} -P ${CMAKE_CURRENT_FUNCTION_LIST_FILE}
            WORKING_DIRECTORY ${CMAKE_CURRENT_BINARY_DIR}
            BYPRODUCTS ${CMAKE_CURRENT_BINARY_DIR}/Version.h
            COMMENT "Checking the firmware version"
            VERBATIM)
endfunction()
