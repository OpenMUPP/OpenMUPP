# SPDX-License-Identifier: GPL-3.0-or-later
# Builds tests/cmake/version again and again in one build directory, with a
# change in git before each build, and checks the version of each build.
#
# Usage: cmake -DDIR=<dir> -DGENERATOR=<generator> -DMAKE_PROGRAM=<path>
#              -DCXX=<compiler> -DGIT=<git> -P VersionCase.cmake
cmake_minimum_required(VERSION 3.21)

set(_root "${CMAKE_CURRENT_LIST_DIR}/../..")
set(_repo "${DIR}/repo")
file(REMOVE_RECURSE "${DIR}")
file(COPY "${CMAKE_CURRENT_LIST_DIR}/version/" DESTINATION "${_repo}")
file(COPY "${_root}/Version.h.in" DESTINATION "${_repo}")
file(COPY "${_root}/cmake/generate_version.cmake" "${_root}/cmake/ImageSize.cmake" DESTINATION "${_repo}/cmake")

# Without this, git finds the repository around DIR
set(ENV{GIT_CEILING_DIRECTORIES} "${DIR}")
foreach (_var GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE)
    unset(ENV{${_var}})
endforeach ()

function(run_git)
    execute_process(COMMAND "${GIT}" -c user.name=test -c user.email=test@example.com -c commit.gpgsign=false
            -c tag.gpgsign=false -c core.hooksPath=/dev/null ${ARGN}
            WORKING_DIRECTORY "${_repo}" COMMAND_ERROR_IS_FATAL ANY OUTPUT_QUIET ERROR_QUIET)
endfunction()

function(configure source build)
    execute_process(COMMAND ${CMAKE_COMMAND} -G "${GENERATOR}" "-DCMAKE_MAKE_PROGRAM=${MAKE_PROGRAM}"
            "-DCMAKE_CXX_COMPILER=${CXX}" -S "${source}" -B "${build}"
            COMMAND_ERROR_IS_FATAL ANY OUTPUT_QUIET)
endfunction()

# Builds, then checks the version in the program, in the name of the copy and in mupp-build.json.
# compiles: ON when the build must compile and link, OFF when it must not
function(check_build step build version compiles)
    execute_process(COMMAND ${CMAKE_COMMAND} --build "${build}" COMMAND_ERROR_IS_FATAL ANY OUTPUT_VARIABLE _out)
    set(_compiled OFF)
    if (_out MATCHES "Building CXX|Linking CXX")
        set(_compiled ON)
    endif ()
    if (NOT _compiled STREQUAL compiles)
        message(FATAL_ERROR "${step}: compiled=${_compiled}, expected ${compiles}\n${_out}")
    endif ()
    # The version of a build without a version tag starts with v0.0.0- in the program only
    string(REGEX REPLACE "^v0\\.0\\.0-" "" _name "${version}")
    if (NOT EXISTS "${build}/copy-${_name}.bin")
        file(GLOB _copies "${build}/copy-*.bin")
        message(FATAL_ERROR "${step}: no copy-${_name}.bin, only ${_copies}\n${_out}")
    endif ()
    file(READ "${build}/copy-${_name}.bin" _program)
    file(READ "${build}/mupp-build.json" _info)
    string(STRIP "${_info}" _info)
    if (NOT _program STREQUAL version OR NOT _info STREQUAL _name)
        message(FATAL_ERROR "${step}: program=${_program} info=${_info}, expected ${version}")
    endif ()
    message(STATUS "${step}: ${version}")
endfunction()

function(describe out)
    execute_process(COMMAND "${GIT}" describe --tags --always WORKING_DIRECTORY "${_repo}"
            COMMAND_ERROR_IS_FATAL ANY OUTPUT_VARIABLE _text OUTPUT_STRIP_TRAILING_WHITESPACE)
    set(${out} "${_text}" PARENT_SCOPE)
endfunction()

set(_build "${DIR}/build")

# Without a git repository, then with one that has no version tag
configure("${_repo}" "${_build}")
check_build("no repository" "${_build}" "v0.0.0-unknown" ON)
check_build("no repository, unchanged" "${_build}" "v0.0.0-unknown" OFF)
run_git(init)
run_git(add .)
run_git(commit -m first)
describe(_hash)
check_build("no tag" "${_build}" "v0.0.0-${_hash}" ON)

run_git(tag v1.2.3)
check_build("new tag" "${_build}" "v1.2.3" ON)
check_build("unchanged" "${_build}" "v1.2.3" OFF)

file(APPEND "${_repo}/Version.h.in" "// change\n")
check_build("local change" "${_build}" "v1.2.3-dirty" ON)
check_build("local change, unchanged" "${_build}" "v1.2.3-dirty" OFF)

run_git(commit -a -m second)
describe(_second)
if (NOT _second MATCHES "^v1\\.2\\.3-1-g")
    message(FATAL_ERROR "unexpected git describe: ${_second}")
endif ()
check_build("commit" "${_build}" "${_second}" ON)

run_git(checkout --detach v1.2.3)
check_build("checkout" "${_build}" "v1.2.3" ON)

# In a worktree, .git is a file
run_git(worktree add --detach "${DIR}/worktree" v1.2.3)
set(_repo "${DIR}/worktree")
configure("${_repo}" "${DIR}/worktree-build")
check_build("worktree" "${DIR}/worktree-build" "v1.2.3" ON)
run_git(commit --allow-empty -m third)
describe(_third)
check_build("worktree, commit" "${DIR}/worktree-build" "${_third}" ON)
check_build("worktree, unchanged" "${DIR}/worktree-build" "${_third}" OFF)
