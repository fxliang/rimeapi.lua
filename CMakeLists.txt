cmake_minimum_required(VERSION 3.16)

project(rimeapi.lua LANGUAGES C CXX)

set(CMAKE_C_STANDARD 99)
set(CMAKE_C_STANDARD_REQUIRED ON)
set(CMAKE_C_EXTENSIONS OFF)
set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_EXTENSIONS OFF)

if(NOT CMAKE_BUILD_TYPE AND NOT CMAKE_CONFIGURATION_TYPES)
  set(CMAKE_BUILD_TYPE Release CACHE STRING "Choose the type of build" FORCE)
endif()

include(CMakeParseArguments)

if(MSVC)
  set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded$<$<CONFIG:Debug>:Debug>")
endif()

function(apply_common_settings target)
  set(options LINK_LUA)
  cmake_parse_arguments(APPLY "${options}" "" "" ${ARGN})

  target_compile_features(${target} PRIVATE cxx_std_17)

  if(NOT WIN32)
    target_compile_options(${target} PRIVATE
      $<$<COMPILE_LANGUAGE:C>:-fPIC>
      $<$<COMPILE_LANGUAGE:CXX>:-fPIC>)
  endif()

  if(APPLE OR DEFINED ENV{TERMUX_VERSION})
    target_compile_definitions(${target} PRIVATE RTLD_DEEPBIND=0)
  endif()

  target_compile_definitions(${target} PRIVATE
    RIME_EXPORTS
    $<$<CONFIG:Debug>:DEBUG>
    $<$<NOT:$<CONFIG:Debug>>:NDEBUG>)

  foreach(RIME_INCLUDE_DIR
      "${CMAKE_SOURCE_DIR}/librime/src"
      "${CMAKE_SOURCE_DIR}/dist/include"
      "${CMAKE_SOURCE_DIR}/include")
    if(EXISTS "${RIME_INCLUDE_DIR}/rime_api.h")
      target_include_directories(${target} PRIVATE "${RIME_INCLUDE_DIR}")
      break()
    endif()
  endforeach()

  if(WIN32)
    target_include_directories(${target} PRIVATE ${CMAKE_SOURCE_DIR}/include)

    if(MSVC)
      target_compile_options(${target} PRIVATE
        $<$<COMPILE_LANGUAGE:C>:/utf-8>
        $<$<COMPILE_LANGUAGE:CXX>:/utf-8>
        $<$<CONFIG:Debug>:/Od>
        $<$<CONFIG:Release>:/O2>
        $<$<CONFIG:RelWithDebInfo>:/O2>
        $<$<CONFIG:MinSizeRel>:/O2>)
    else()
      target_link_libraries(${target} PRIVATE pthread dl)
      target_compile_options(${target} PRIVATE
        $<$<CONFIG:Debug>:-g>
        $<$<CONFIG:Debug>:-O0>
        $<$<NOT:$<CONFIG:Debug>>:-O2>)
      # ${target} link static runtime
      target_compile_options(${target} PRIVATE
        $<$<COMPILE_LANGUAGE:C>:-static-libgcc -static-libstdc++ -static>
        $<$<COMPILE_LANGUAGE:CXX>:-static-libgcc -static-libstdc++ -static>)
      # ${target} link static
      target_link_options(${target} PRIVATE "-static")
    endif()

  else()
    target_link_libraries(${target} PRIVATE pthread dl)
    target_compile_options(${target} PRIVATE
      $<$<CONFIG:Debug>:-g>
      $<$<CONFIG:Debug>:-O0>
      $<$<NOT:$<CONFIG:Debug>>:-O2>)

    if(APPLE)
      target_include_directories(${target} PRIVATE ${CMAKE_SOURCE_DIR}/include)
      target_link_options(${target} PRIVATE "-Wl,-rpath,@loader_path")
    else()
      target_link_options(${target} PRIVATE "-Wl,-rpath,$ORIGIN")
    endif()
  endif()

  if(APPLY_LINK_LUA)
    add_dependencies(${target} lua5.4)
    target_link_libraries(${target} PRIVATE lua5.4)
  endif()
endfunction()

add_executable(lua lua5.4/onelua.c)
target_compile_features(lua PRIVATE c_std_99)
if (NOT WIN32)
  target_compile_definitions(lua PRIVATE LUA_USE_LINUX)
  target_compile_options(lua PRIVATE -fPIC)
  target_link_libraries(lua PRIVATE m)
  if(APPLE)
    target_link_options(lua PRIVATE "-Wl,-export_dynamic")
  else()
    target_link_options(lua PRIVATE "-Wl,--export-dynamic")
  endif()
endif()

add_library(lua5.4 STATIC lua5.4/onelua.c)
target_compile_features(lua5.4 PRIVATE c_std_99)
target_compile_definitions(lua5.4 PUBLIC MAKE_LIB)
target_include_directories(lua5.4 PUBLIC ${CMAKE_SOURCE_DIR}/lua5.4)
if(NOT WIN32)
  target_compile_definitions(lua5.4 PRIVATE LUA_USE_LINUX)
  set_target_properties(lua5.4 PROPERTIES POSITION_INDEPENDENT_CODE ON)
  target_link_libraries(lua5.4 PUBLIC m)
endif()

add_subdirectory(src/interop)

option(RIMEAPI_BUILD_BINDINGS "Build the librime Lua module and notification bridge" ON)
if(RIMEAPI_BUILD_BINDINGS)
add_library(rimeapi_lua SHARED src/main.cpp src/line_editor.cc)
target_link_libraries(rimeapi_lua PRIVATE lua_interop)
target_compile_definitions(rimeapi_lua PRIVATE BUILD_AS_LUA_MODULE)
set_target_properties(rimeapi_lua PROPERTIES OUTPUT_NAME "rimeapi_lua")
if(NOT WIN32)
  set_target_properties(rimeapi_lua PROPERTIES PREFIX "")
elseif(NOT MSVC)
  set_target_properties(rimeapi_lua PROPERTIES PREFIX "")
endif()
apply_common_settings(rimeapi_lua LINK_LUA)

add_library(noti_bridge SHARED src/noti_bridge.cpp src/line_editor.cc)
apply_common_settings(noti_bridge)
if(NOT WIN32)
  set_target_properties(noti_bridge PROPERTIES PREFIX "")
elseif(NOT MSVC)
  set_target_properties(noti_bridge PROPERTIES PREFIX "")
endif()
endif() # RIMEAPI_BUILD_BINDINGS

include(CTest)
if(BUILD_TESTING)
  add_executable(lua_lifetime_test tests/interop/lifetime_test.cpp)
  target_link_libraries(lua_lifetime_test PRIVATE lua_interop ${CMAKE_DL_LIBS})
  add_test(NAME lua_lifetime COMMAND lua_lifetime_test)
  add_executable(lua_object_test tests/interop/object_test.cpp tests/interop/fixture.cpp)
  target_link_libraries(lua_object_test PRIVATE lua_interop ${CMAKE_DL_LIBS})
  add_test(NAME lua_object COMMAND lua_object_test)
  if(TARGET lua_interop_bench)
    add_test(NAME lua_interop_bench_smoke
      COMMAND lua_interop_bench --iterations 1024 --samples 1)
  endif()
  if(RIMEAPI_BUILD_BINDINGS)
    add_executable(rime_ownership_test tests/rime_ownership_test.cpp)
    target_link_libraries(rime_ownership_test PRIVATE lua_interop)
    apply_common_settings(rime_ownership_test)
    add_test(NAME rime_ownership COMMAND rime_ownership_test)
  endif()
endif()

if(WIN32)
  if(CMAKE_SIZEOF_VOID_P EQUAL 8)
    set(RIME_DLL_PATH "${CMAKE_SOURCE_DIR}/lib64/rime.dll")
  else()
    set(RIME_DLL_PATH "${CMAKE_SOURCE_DIR}/lib/rime.dll")
  endif()
endif()

if(CMAKE_INSTALL_PREFIX_INITIALIZED_TO_DEFAULT)
  set(CMAKE_INSTALL_PREFIX "${CMAKE_SOURCE_DIR}" CACHE PATH "Install path prefix" FORCE)
endif()

install(TARGETS lua
  RUNTIME DESTINATION .)

option(RIMEAPI_BUILD_RIMEPLUM "Build rimeplum Lua bindings with Cargo (requires a sibling rime-cli checkout)" OFF)
if(RIMEAPI_BUILD_RIMEPLUM)
  if(WIN32)
    message(FATAL_ERROR "Build rimeplum on Windows with scripts/build-rimeplum.ps1 after building the Lua runtimes")
  endif()
  add_custom_target(rimeplum ALL
    COMMAND sh "${CMAKE_SOURCE_DIR}/scripts/build-rimeplum.sh"
    WORKING_DIRECTORY "${CMAKE_SOURCE_DIR}"
    COMMENT "Building rimeplum Lua modules")
endif()

if(RIMEAPI_BUILD_BINDINGS)
install(TARGETS rimeapi_lua noti_bridge
  LIBRARY DESTINATION .
  RUNTIME DESTINATION .)

if(WIN32 AND RIME_DLL_PATH AND EXISTS "${RIME_DLL_PATH}")
  install(FILES "${RIME_DLL_PATH}" DESTINATION .)
endif()
endif() # RIMEAPI_BUILD_BINDINGS
