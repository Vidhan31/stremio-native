cmake_minimum_required(VERSION 3.28...4.4)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_CXX_SCAN_FOR_MODULES OFF)

set(CMAKE_TLS_VERIFY ON)
set(CMAKE_POSITION_INDEPENDENT_CODE ON)
set(CMAKE_EXPORT_COMPILE_COMMANDS ON)

# Strip empty entries and fall back to QT_DIR, CMAKE_PREFIX_PATH, or Distrobox/local Qt 6.12.
if(DEFINED CMAKE_PREFIX_PATH)
    list(REMOVE_ITEM CMAKE_PREFIX_PATH "")
endif()
if(NOT CMAKE_PREFIX_PATH)
    if(DEFINED ENV{QT_DIR} AND NOT "$ENV{QT_DIR}" STREQUAL "")
        list(APPEND CMAKE_PREFIX_PATH "$ENV{QT_DIR}")
    elseif(DEFINED ENV{CMAKE_PREFIX_PATH} AND NOT "$ENV{CMAKE_PREFIX_PATH}" STREQUAL "")
        list(APPEND CMAKE_PREFIX_PATH "$ENV{CMAKE_PREFIX_PATH}")
    elseif(EXISTS "/opt/qt/6.12.1/gcc_64")
        list(APPEND CMAKE_PREFIX_PATH "/opt/qt/6.12.1/gcc_64")
    elseif(EXISTS "$ENV{HOME}/Qt/6.12.1/gcc_64")
        list(APPEND CMAKE_PREFIX_PATH "$ENV{HOME}/Qt/6.12.1/gcc_64")
    elseif(EXISTS "$ENV{HOME}/Qt/6.12.0/gcc_64")
        list(APPEND CMAKE_PREFIX_PATH "$ENV{HOME}/Qt/6.12.0/gcc_64")
    endif()
endif()

project(StremioQt VERSION 1.0.6 LANGUAGES C CXX)

option(STREMIO_QT_WERROR "Treat compiler warnings as errors for first-party C++ targets" ON)
option(ENABLE_CLANG_TIDY "Enable clang-tidy static analysis on first-party targets" OFF)
option(ENABLE_LTO "Enable Link-Time Optimization (LTO) for release executables" OFF)

set(CMAKE_INSTALL_RPATH "$ORIGIN:$ORIGIN/../lib:$ORIGIN/lib")
set(CMAKE_BUILD_WITH_INSTALL_RPATH FALSE)
set(CMAKE_INSTALL_RPATH_USE_LINK_PATH TRUE)
set(CMAKE_RUNTIME_OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}")

find_package(Qt6 6.12 REQUIRED COMPONENTS
    Gui
    Qml
    QmlPrivate
    Quick
    QuickPrivate
    QuickLayouts
    QuickLayoutsPrivate
    QuickTemplates2
    QuickTemplates2Private
    Svg
)
qt_standard_project_setup(REQUIRES 6.12)

include(cmake/CompilerFlags.cmake)
include(FetchContent)

# Fetch Corrosion (CMake <-> Cargo integration)
FetchContent_Declare(
    Corrosion
    GIT_REPOSITORY https://github.com/corrosion-rs/corrosion.git
    GIT_TAG        v0.6.0
    GIT_SHALLOW    TRUE
)
FetchContent_MakeAvailable(Corrosion)

# CMake drives Cargo for the Rust bridge crate while sharing the workspace Cargo.lock and target/.
corrosion_import_crate(
    MANIFEST_PATH "${CMAKE_CURRENT_SOURCE_DIR}/../Cargo.toml"
    CRATES qt-bridge
    LOCKED
)

corrosion_add_cxxbridge(qt_bridge_cxx
    CRATE qt_bridge
    FILES lib.rs
)

target_include_directories(qt_bridge_cxx
    PRIVATE
        ${CMAKE_CURRENT_SOURCE_DIR}/src
)

set_target_properties(qt_bridge_cxx qt_bridge PROPERTIES
    LINK_INTERFACE_MULTIPLICITY 2
)

# Corrosion propagates Rust std native-static-libs, but not native dependencies
# emitted by workspace build scripts (libtorrent-sys/vcpkg, playback-mpv, rodio/alsa).
set(STREMIO_RUST_NATIVE_LIBS "")
if(UNIX AND NOT APPLE)
    set(_stremio_vcpkg_triplet "$ENV{VCPKGRS_TRIPLET}")
    if(_stremio_vcpkg_triplet STREQUAL "")
        set(_stremio_vcpkg_triplet "x64-linux-release")
    endif()
    set(_stremio_vcpkg_lib_dir "")
    if(DEFINED ENV{VCPKG_INSTALLED_DIR} AND EXISTS "$ENV{VCPKG_INSTALLED_DIR}/${_stremio_vcpkg_triplet}/lib")
        set(_stremio_vcpkg_lib_dir "$ENV{VCPKG_INSTALLED_DIR}/${_stremio_vcpkg_triplet}/lib")
    elseif(EXISTS "/opt/vcpkg/installed/${_stremio_vcpkg_triplet}/lib")
        set(_stremio_vcpkg_lib_dir "/opt/vcpkg/installed/${_stremio_vcpkg_triplet}/lib")
    endif()

    find_library(STREMIO_MPV_LIBRARY
        NAMES mpv
        HINTS "$ENV{STREMIO_MPV_DIR}/lib" "/opt/stremio-mpv/lib"
        REQUIRED
    )
    find_library(STREMIO_ASOUND_LIBRARY NAMES asound REQUIRED)

    list(APPEND STREMIO_RUST_NATIVE_LIBS
        "${STREMIO_MPV_LIBRARY}"
        "${STREMIO_ASOUND_LIBRARY}"
    )

    if(NOT _stremio_vcpkg_lib_dir STREQUAL "")
        foreach(_vcpkg_lib IN ITEMS
            torrent-rasterbar
            ssl
            crypto
            boost_random
            boost_container
            boost_date_time
            boost_chrono
            boost_context
        )
            find_library(_found_${_vcpkg_lib}
                NAMES ${_vcpkg_lib}
                PATHS "${_stremio_vcpkg_lib_dir}"
                NO_DEFAULT_PATH
                REQUIRED
            )
            list(APPEND STREMIO_RUST_NATIVE_LIBS "${_found_${_vcpkg_lib}}")
        endforeach()
    else()
        find_package(PkgConfig REQUIRED)
        pkg_check_modules(STREMIO_LIBTORRENT REQUIRED IMPORTED_TARGET libtorrent-rasterbar)
        list(APPEND STREMIO_RUST_NATIVE_LIBS PkgConfig::STREMIO_LIBTORRENT)
    endif()
elseif(WIN32)
    set(_stremio_vcpkg_triplet "$ENV{VCPKGRS_TRIPLET}")
    if(_stremio_vcpkg_triplet STREQUAL "")
        set(_stremio_vcpkg_triplet "x64-windows-static-md")
    endif()
    if(DEFINED ENV{VCPKG_INSTALLED_DIR} AND EXISTS "$ENV{VCPKG_INSTALLED_DIR}/${_stremio_vcpkg_triplet}/lib")
        set(_stremio_vcpkg_lib_dir "$ENV{VCPKG_INSTALLED_DIR}/${_stremio_vcpkg_triplet}/lib")
        foreach(_vcpkg_lib IN ITEMS torrent-rasterbar libssl libcrypto)
            find_library(_found_${_vcpkg_lib}
                NAMES ${_vcpkg_lib}
                PATHS "${_stremio_vcpkg_lib_dir}"
                NO_DEFAULT_PATH
            )
            if(_found_${_vcpkg_lib})
                list(APPEND STREMIO_RUST_NATIVE_LIBS "${_found_${_vcpkg_lib}}")
            endif()
        endforeach()
    endif()
    file(READ "${CMAKE_CURRENT_SOURCE_DIR}/../mpv.lock.json" _stremio_mpv_lock_json)
    string(JSON _stremio_mpv_sha256 GET "${_stremio_mpv_lock_json}" "distribution" "sha256")
    string(SUBSTRING "${_stremio_mpv_sha256}" 0 16 _stremio_mpv_cache_key)
    string(JSON _stremio_mpv_link_name GET "${_stremio_mpv_lock_json}" "artifacts" "windows-x86_64-v3-dynamic" "linkName")
    string(JSON _stremio_mpv_import_file GET "${_stremio_mpv_lock_json}" "artifacts" "windows-x86_64-v3-dynamic" "importLibrary" "file")
    get_filename_component(_stremio_mpv_import_dir "${_stremio_mpv_import_file}" DIRECTORY)
    get_filename_component(_stremio_mpv_import_name "${_stremio_mpv_import_file}" NAME)

    set(_stremio_mpv_hints "")
    if(DEFINED ENV{STREMIO_MPV_DIR} AND NOT "$ENV{STREMIO_MPV_DIR}" STREQUAL "")
        list(APPEND _stremio_mpv_hints "$ENV{STREMIO_MPV_DIR}/${_stremio_mpv_import_dir}")
    else()
        if(DEFINED ENV{CARGO_TARGET_DIR} AND NOT "$ENV{CARGO_TARGET_DIR}" STREQUAL "")
            list(APPEND _stremio_mpv_hints
                "$ENV{CARGO_TARGET_DIR}/.mpv-cache/${_stremio_mpv_cache_key}/${_stremio_mpv_import_dir}"
                "$ENV{CARGO_TARGET_DIR}/x86_64-pc-windows-msvc/.mpv-cache/${_stremio_mpv_cache_key}/${_stremio_mpv_import_dir}"
            )
        endif()
        list(APPEND _stremio_mpv_hints
            "${CMAKE_BINARY_DIR}/cargo/build/.mpv-cache/${_stremio_mpv_cache_key}/${_stremio_mpv_import_dir}"
            "${CMAKE_BINARY_DIR}/cargo/build/x86_64-pc-windows-msvc/.mpv-cache/${_stremio_mpv_cache_key}/${_stremio_mpv_import_dir}"
            "${CMAKE_CURRENT_SOURCE_DIR}/../target/.mpv-cache/${_stremio_mpv_cache_key}/${_stremio_mpv_import_dir}"
            "${CMAKE_CURRENT_SOURCE_DIR}/../target/x86_64-pc-windows-msvc/.mpv-cache/${_stremio_mpv_cache_key}/${_stremio_mpv_import_dir}"
        )
    endif()

    find_library(STREMIO_MPV_LIBRARY
        NAMES "${_stremio_mpv_import_name}" "${_stremio_mpv_link_name}"
        HINTS ${_stremio_mpv_hints}
        NO_DEFAULT_PATH
    )

    if(STREMIO_MPV_LIBRARY)
        list(APPEND STREMIO_RUST_NATIVE_LIBS "${STREMIO_MPV_LIBRARY}")
    else()
        # playback-mpv/build.rs downloads/caches the import library during cargo build;
        # keep it on the link line and verify it exists before linking executables.
        list(APPEND STREMIO_RUST_NATIVE_LIBS "${_stremio_mpv_import_name}")
        set(_stremio_mpv_deferred_link_dirs ${_stremio_mpv_hints})
    endif()

    list(APPEND STREMIO_RUST_NATIVE_LIBS
        crypt32
        user32
        gdi32
        advapi32
        iphlpapi
        dbghelp
    )
endif()

if(ENABLE_CLANG_TIDY)
    find_program(CLANG_TIDY_EXE NAMES clang-tidy-22 clang-tidy-21 clang-tidy-20 clang-tidy-19 clang-tidy-18 clang-tidy)
    if(CLANG_TIDY_EXE)
        set(CMAKE_CXX_CLANG_TIDY "${CLANG_TIDY_EXE}")
        message(STATUS "clang-tidy static analysis enabled: ${CLANG_TIDY_EXE}")
    else()
        message(FATAL_ERROR "ENABLE_CLANG_TIDY is ON but clang-tidy was not found")
    endif()
endif()

if(STREMIO_QT_WERROR)
    set(CMAKE_COMPILE_WARNING_AS_ERROR ON)
endif()

# Keep Corrosion-generated CXX glue free of strict first-party clang-tidy/werror overrides.
set_target_properties(qt_bridge_cxx PROPERTIES
    COMPILE_WARNING_AS_ERROR OFF
    CXX_CLANG_TIDY ""
    C_CLANG_TIDY ""
)

set(STREMIO_QML_FILES
    src/ui/Main.qml
    src/ui/theme/Theme.qml
    src/ui/components/AddonDetailsDialog.qml
    src/ui/components/AppAvatar.qml
    src/ui/components/AppBanner.qml
    src/ui/components/AppButton.qml
    src/ui/components/AppCheckBox.qml
    src/ui/components/AppChip.qml
    src/ui/components/AppComboBox.qml
    src/ui/components/AppIcon.qml
    src/ui/components/AppIconButton.qml
    src/ui/components/AppScrollBar.qml
    src/ui/components/AppTextField.qml
    src/ui/components/CatalogCustomizationDialog.qml
    src/ui/components/CatalogCustomizationPane.qml
    src/ui/components/CatalogShelf.qml
    src/ui/components/MediaCard.qml
    src/ui/components/MetaPreviewPane.qml
    src/ui/components/NavRail.qml
    src/ui/components/NavRailButton.qml
    src/ui/components/PasswordResetDialog.qml
    src/ui/components/ProfilePickerView.qml
    src/ui/components/ShareDialog.qml
    src/ui/components/TopBar.qml
    src/ui/pages/AddonsPage.qml
    src/ui/pages/AuthPage.qml
    src/ui/pages/BoardPage.qml
    src/ui/pages/CalendarPage.qml
    src/ui/pages/DetailsPage.qml
    src/ui/pages/DiscoverPage.qml
    src/ui/pages/LibraryPage.qml
    src/ui/pages/PlaceholderTabPage.qml
    src/ui/pages/PlayerPlaceholderPage.qml
    src/ui/pages/SearchPage.qml
    src/ui/pages/StartupSplashPage.qml
)

set_source_files_properties(src/ui/theme/Theme.qml PROPERTIES
    QT_QML_SINGLETON_TYPE TRUE
    QT_RESOURCE_ALIAS Theme.qml
)

foreach(_qml_file IN LISTS STREMIO_QML_FILES)
    if(NOT _qml_file STREQUAL "src/ui/theme/Theme.qml")
        get_filename_component(_qml_name "${_qml_file}" NAME)
        set_source_files_properties("${_qml_file}" PROPERTIES
            QT_RESOURCE_ALIAS "${_qml_name}"
        )
    endif()
endforeach()

file(GLOB STREMIO_ICON_ASSETS RELATIVE "${CMAKE_CURRENT_SOURCE_DIR}" CONFIGURE_DEPENDS "assets/icons/*.svg")
file(GLOB STREMIO_IMAGE_ASSETS RELATIVE "${CMAKE_CURRENT_SOURCE_DIR}" CONFIGURE_DEPENDS "assets/images/*")
file(GLOB STREMIO_FONT_ASSETS RELATIVE "${CMAKE_CURRENT_SOURCE_DIR}" CONFIGURE_DEPENDS "assets/fonts/*")

qt_add_library(stremio_qt_ui STATIC)
qt_add_qml_module(stremio_qt_ui
    URI Stremio
    VERSION 1.0
    OUTPUT_DIRECTORY "${CMAKE_BINARY_DIR}/Stremio"
    NO_GENERATE_EXTRA_QMLDIRS
    IMPORTS
        QtQuick
        QtQuick.Layouts
        QtQuick.Templates
    SOURCES
        src/AddonListModel.cpp
        src/AddonListModel.h
        src/AddonsController.cpp
        src/AddonsController.h
        src/AuthController.cpp
        src/AuthController.h
        src/BoardController.cpp
        src/BoardController.h
        src/BoardSectionModel.cpp
        src/BoardSectionModel.h
        src/BridgeCallbacks.h
        src/BridgeClient.cpp
        src/BridgeClient.h
        src/BridgeTypes.h
        src/CalendarCellListModel.cpp
        src/CalendarCellListModel.h
        src/CalendarController.cpp
        src/CalendarController.h
        src/CalendarItemListModel.cpp
        src/CalendarItemListModel.h
        src/ContentSettingsController.cpp
        src/ContentSettingsController.h
        src/ContentSettingsModel.cpp
        src/ContentSettingsModel.h
        src/ControllerUtils.h
        src/DetailsController.cpp
        src/DetailsController.h
        src/DiscoverController.cpp
        src/DiscoverController.h
        src/DiscoverFilterModel.cpp
        src/DiscoverFilterModel.h
        src/EpisodeListModel.cpp
        src/EpisodeListModel.h
        src/LibraryController.cpp
        src/LibraryController.h
        src/MediaCardListModel.cpp
        src/MediaCardListModel.h
        src/NavigationState.cpp
        src/NavigationState.h
        src/ProfileListModel.cpp
        src/ProfileListModel.h
        src/ProfilePickerController.cpp
        src/ProfilePickerController.h
        src/SearchController.cpp
        src/SearchController.h
        src/SearchSuggestionModel.cpp
        src/SearchSuggestionModel.h
        src/StreamListModel.cpp
        src/StreamListModel.h
        src/StremioIconProvider.cpp
        src/StremioIconProvider.h
        src/StremioImageProvider.cpp
        src/StremioImageProvider.h
        src/ThemeHelper.cpp
        src/ThemeHelper.h
    QML_FILES
        ${STREMIO_QML_FILES}
    RESOURCES
        ${STREMIO_ICON_ASSETS}
        ${STREMIO_IMAGE_ASSETS}
        ${STREMIO_FONT_ASSETS}
)

target_include_directories(stremio_qt_ui
    PUBLIC
        ${CMAKE_CURRENT_SOURCE_DIR}/src
)

target_link_libraries(stremio_qt_ui
    PUBLIC
        Qt6::Gui
        Qt6::Qml
        Qt6::QmlPrivate
        Qt6::Quick
        Qt6::QuickPrivate
        Qt6::QuickLayouts
        Qt6::QuickLayoutsPrivate
        Qt6::QuickTemplates2
        Qt6::QuickTemplates2Private
        Qt6::Svg
        qt_bridge_cxx
        qt_bridge
        ${STREMIO_RUST_NATIVE_LIBS}
    PRIVATE
        stremio::compiler_flags
)

if(_stremio_mpv_deferred_link_dirs)
    target_link_directories(stremio_qt_ui
        PUBLIC
            ${_stremio_mpv_deferred_link_dirs}
    )
    string(JOIN "|" _stremio_mpv_hints_joined ${_stremio_mpv_deferred_link_dirs})
endif()

qt_add_executable(stremio-qt
    src/main.cpp
)

target_compile_definitions(stremio-qt
    PRIVATE
        STREMIO_QT_VERSION="${PROJECT_VERSION}"
)

target_link_libraries(stremio-qt
    PRIVATE
        stremio_qt_ui
        stremio_qt_uiplugin
        stremio::compiler_flags
)

if(_stremio_mpv_deferred_link_dirs)
    add_custom_command(TARGET stremio-qt PRE_LINK
        COMMAND "${CMAKE_COMMAND}"
            "-DMPV_IMPORT_NAME=${_stremio_mpv_import_name}"
            "-DMPV_HINTS=${_stremio_mpv_hints_joined}"
            -P "${CMAKE_CURRENT_SOURCE_DIR}/cmake/CheckMpvImportLib.cmake"
        COMMENT "Verifying Windows mpv import library after playback-mpv build"
        VERBATIM
    )
endif()

if(ENABLE_LTO)
    include(CheckIPOSupported)
    check_ipo_supported(RESULT ipo_supported OUTPUT ipo_error)
    if(ipo_supported)
        set_target_properties(stremio-qt PROPERTIES INTERPROCEDURAL_OPTIMIZATION_RELEASE TRUE)
    endif()
endif()

# Formatting targets (clang-format & qmlformat)
find_program(CLANG_FORMAT_BIN
    NAMES clang-format clang-format-22 clang-format-21 clang-format-20 clang-format-19 clang-format-18 clang-format-17
)

find_program(QMLFORMAT_BIN
    NAMES qmlformat qmlformat-qt6
    HINTS
        ${QT6_INSTALL_BINS}
        ${_qt6_install_prefix}/bin
)

if(CLANG_FORMAT_BIN)
    file(GLOB_RECURSE ALL_CXX_SOURCE_FILES
        ${CMAKE_CURRENT_SOURCE_DIR}/src/*.cpp
        ${CMAKE_CURRENT_SOURCE_DIR}/src/*.h
        ${CMAKE_CURRENT_SOURCE_DIR}/tests/*.cpp
    )
    add_custom_target(format-cpp
        COMMAND ${CLANG_FORMAT_BIN} -i -style=file ${ALL_CXX_SOURCE_FILES}
        COMMENT "Formatting C++ source files with clang-format"
    )
    add_custom_target(format-check-cpp
        COMMAND ${CLANG_FORMAT_BIN} --dry-run --Werror -style=file ${ALL_CXX_SOURCE_FILES}
        COMMENT "Checking C++ source file formatting with clang-format"
    )
endif()

if(QMLFORMAT_BIN)
    file(GLOB_RECURSE ALL_QML_SOURCE_FILES
        ${CMAKE_CURRENT_SOURCE_DIR}/src/ui/*.qml
    )
    add_custom_target(format-qml
        COMMAND ${QMLFORMAT_BIN} --inplace ${ALL_QML_SOURCE_FILES}
        COMMENT "Formatting QML source files with qmlformat"
    )
endif()

if(TARGET format-cpp AND TARGET format-qml)
    add_custom_target(format
        DEPENDS format-cpp format-qml
        COMMENT "Formatting all C++ and QML files"
    )
elseif(TARGET format-cpp)
    add_custom_target(format DEPENDS format-cpp)
elseif(TARGET format-qml)
    add_custom_target(format DEPENDS format-qml)
endif()

add_custom_target(check-aot
    COMMAND bash "${CMAKE_CURRENT_SOURCE_DIR}/scripts/check-aot-stats.sh" "${CMAKE_BINARY_DIR}"
    DEPENDS all_aotstats
    COMMENT "Validating QML AOT compilation statistics"
)

include(CTest)
enable_testing()

if(BUILD_TESTING)
    find_package(Qt6 6.12 REQUIRED COMPONENTS Test)

    qt_add_executable(test_bridge
        tests/test_bridge.cpp
    )
    target_link_libraries(test_bridge
        PRIVATE
            stremio_qt_ui
            stremio_qt_uiplugin
            stremio::compiler_flags
            Qt6::Test
    )
    set_target_properties(test_bridge PROPERTIES
        INTERPROCEDURAL_OPTIMIZATION FALSE
        CXX_CLANG_TIDY ""
        C_CLANG_TIDY ""
    )

    if(_stremio_mpv_deferred_link_dirs)
        add_custom_command(TARGET test_bridge PRE_LINK
            COMMAND "${CMAKE_COMMAND}"
                "-DMPV_IMPORT_NAME=${_stremio_mpv_import_name}"
                "-DMPV_HINTS=${_stremio_mpv_hints_joined}"
                -P "${CMAKE_CURRENT_SOURCE_DIR}/cmake/CheckMpvImportLib.cmake"
            COMMENT "Verifying Windows mpv import library after playback-mpv build"
            VERBATIM
        )
    endif()

    add_test(NAME BridgeSmokeTest COMMAND test_bridge)
    set_tests_properties(BridgeSmokeTest PROPERTIES
        ENVIRONMENT "QT_QPA_PLATFORM=offscreen"
        TIMEOUT 60
    )

    if(UNIX AND NOT APPLE)
        add_test(NAME NoQtCopyRelocTest
            COMMAND bash "${CMAKE_CURRENT_SOURCE_DIR}/scripts/check-no-qt-copy-reloc.sh" "$<TARGET_FILE:stremio-qt>"
        )
    endif()
endif()
