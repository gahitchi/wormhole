cmake_minimum_required(VERSION 3.20)
project(wormhole_gdk_service_reference LANGUAGES CXX)

if(NOT WIN32 OR NOT MSVC OR NOT CMAKE_SIZEOF_VOID_P EQUAL 8)
  message(FATAL_ERROR "Use a licensed Windows GDK installation and x64 MSVC")
endif()
set(GDK_GAMEKIT "" CACHE PATH "Official GDK GRDK/GameKit directory")
if(NOT IS_DIRECTORY "${GDK_GAMEKIT}/Include" OR
   NOT EXISTS "${GDK_GAMEKIT}/Lib/amd64/xgameruntime.lib")
  message(FATAL_ERROR "Specify the installed official GDK GameKit directory")
endif()
add_executable(wormhole-gdk-connectivity connectivity.cpp)
target_compile_features(wormhole-gdk-connectivity PRIVATE cxx_std_17)
target_compile_definitions(wormhole-gdk-connectivity PRIVATE
  _GAMING_DESKTOP WINAPI_FAMILY=WINAPI_FAMILY_DESKTOP_APP)
target_include_directories(wormhole-gdk-connectivity PRIVATE "${GDK_GAMEKIT}/Include")
target_link_libraries(wormhole-gdk-connectivity PRIVATE
  "${GDK_GAMEKIT}/Lib/amd64/xgameruntime.lib" Advapi32)
target_compile_options(wormhole-gdk-connectivity PRIVATE /W4 /WX)
