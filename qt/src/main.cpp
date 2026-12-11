#include "BridgeClient.h"
#include "ProfilePickerController.h"
#include "StremioImageProvider.h"
#include "qt_bridge_cxx/lib.h"

#include <QFont>
#include <QFontDatabase>
#include <QGuiApplication>
#include <QIcon>
#include <QMetaObject>
#include <QQmlComponent>
#include <QQmlEngine>
#include <QQuickWindow>
#include <QSGRendererInterface>
#include <QScopedPointer>
#include <QSocketNotifier>
#include <QUrl>
#include <QtQml/QQmlExtensionPlugin>

#include <clocale>
#include <cstdio>
#include <exception>
#if defined(Q_OS_UNIX)
#include <csignal>

#include <sys/socket.h>
#include <unistd.h>
#elif defined(Q_OS_WIN)
#include <atomic>
#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#endif

Q_IMPORT_QML_PLUGIN(StremioPlugin)

using namespace Qt::StringLiterals;

#if defined(Q_OS_UNIX)
namespace {

int g_sigFd[2] = {-1, -1};

void unixSignalHandler(int /*sig*/) {
    const char byte = 1;
    if (g_sigFd[0] >= 0) {
        const auto written = ::write(g_sigFd[0], &byte, sizeof(byte));
        (void)written;
    }
}

void installUnixSignalHandlers(QCoreApplication& app) {
    if (::socketpair(AF_UNIX, SOCK_STREAM, 0, g_sigFd) != 0) {
        return;
    }
    auto* notifier = new QSocketNotifier(g_sigFd[1], QSocketNotifier::Read, &app);
    QObject::connect(notifier, &QSocketNotifier::activated, &app, [&app, notifier]() {
        notifier->setEnabled(false);
        char byte = 0;
        const auto bytesRead = ::read(g_sigFd[1], &byte, sizeof(byte));
        (void)bytesRead;
        app.quit();
        notifier->setEnabled(true);
    });

    struct sigaction sa {};
    sa.sa_handler = unixSignalHandler;
    sigemptyset(&sa.sa_mask);
    sa.sa_flags = SA_RESTART;
    ::sigaction(SIGINT, &sa, nullptr);
    ::sigaction(SIGTERM, &sa, nullptr);
}

} // namespace
#elif defined(Q_OS_WIN)
namespace {

std::atomic<QCoreApplication*> g_winApp {nullptr};

BOOL WINAPI windowsCtrlHandler(DWORD ctrlType) {
    switch (ctrlType) {
        case CTRL_C_EVENT:
        case CTRL_BREAK_EVENT:
        case CTRL_CLOSE_EVENT:
        case CTRL_LOGOFF_EVENT:
        case CTRL_SHUTDOWN_EVENT:
            if (auto* app = g_winApp.load(std::memory_order_acquire)) {
                QMetaObject::invokeMethod(app, &QCoreApplication::quit, Qt::QueuedConnection);
                return TRUE;
            }
            return FALSE;
        default:
            return FALSE;
    }
}

void installWindowsCtrlHandler(QCoreApplication& app) {
    g_winApp.store(&app, std::memory_order_release);
    ::SetConsoleCtrlHandler(windowsCtrlHandler, TRUE);
}

void uninstallWindowsCtrlHandler() {
    g_winApp.store(nullptr, std::memory_order_release);
    ::SetConsoleCtrlHandler(windowsCtrlHandler, FALSE);
}

} // namespace
#endif

#ifndef STREMIO_QT_VERSION
#define STREMIO_QT_VERSION "0.0.0-dev"
#endif

int main(int argc, char* argv[]) {
    try {
        if (stremio::bridge::run_crash_reporter_from_args()) {
            return 0;
        }
    } catch (const std::exception& error) {
        std::fprintf(stderr, "failed to run crash reporter: %s\n", error.what());
        return 1;
    }

#if defined(Q_OS_LINUX)
    if (qEnvironmentVariableIsEmpty("QT_QPA_PLATFORM") && !qEnvironmentVariableIsEmpty("WAYLAND_DISPLAY")) {
        qputenv("QT_QPA_PLATFORM", "wayland");
    }
#endif

#if defined(Q_OS_WIN)
    QQuickWindow::setGraphicsApi(QSGRendererInterface::Direct3D11);
#elif defined(Q_OS_LINUX) || defined(Q_OS_MACOS)
    QQuickWindow::setGraphicsApi(QSGRendererInterface::OpenGL);
#endif

    QGuiApplication app(argc, argv);
    std::setlocale(LC_NUMERIC, "C");
#if defined(Q_OS_UNIX)
    installUnixSignalHandlers(app);
#elif defined(Q_OS_WIN)
    installWindowsCtrlHandler(app);
#endif

    QGuiApplication::setApplicationName(u"Stremio"_s);
    QGuiApplication::setApplicationVersion(u"" STREMIO_QT_VERSION ""_s);
    QGuiApplication::setOrganizationName(u"Stremio"_s);
    QGuiApplication::setOrganizationDomain(u"stremio.com"_s);
    QGuiApplication::setDesktopFileName(u"com.stremio.Stremio"_s);
    QGuiApplication::setQuitOnLastWindowClosed(true);
    QGuiApplication::setWindowIcon(QIcon(u":/qt/qml/Stremio/assets/images/app_icon.png"_s));

    const int fontId = QFontDatabase::addApplicationFont(u":/qt/qml/Stremio/assets/fonts/PlusJakartaSans.ttf"_s);
    if (fontId >= 0) {
        const QStringList families = QFontDatabase::applicationFontFamilies(fontId);
        if (!families.isEmpty()) {
            QFont defaultFont = QGuiApplication::font();
            defaultFont.setFamily(families.constFirst());
            QGuiApplication::setFont(defaultFont);
        }
    }

    QQmlEngine engine;
    QObject::connect(&engine, &QQmlEngine::quit, &app, &QCoreApplication::quit);
    QObject::connect(&engine, &QQmlEngine::exit, &app, &QCoreApplication::exit);

    auto* imageProvider = stremio::qt::registerStremioImageProviders(engine);
    auto* bridge = engine.singletonInstance<stremio::qt::BridgeClient*>(u"Stremio"_s, u"BridgeClient"_s);

    int exitCode = 0;
    {
        QQmlComponent mainComponent(&engine, QUrl(u"qrc:/qt/qml/Stremio/Main.qml"_s));
        if (mainComponent.isError()) {
            for (const auto& error : mainComponent.errors()) {
                qCritical().noquote() << error.toString();
            }
            return 1;
        }
        const QScopedPointer<QObject> mainRoot(mainComponent.create());
        auto* mainWindow = qobject_cast<QQuickWindow*>(mainRoot.data());
        if (mainWindow == nullptr) {
            qCritical("Main.qml root item is not a QQuickWindow");
            return 1;
        }
        if (bridge != nullptr) {
            QObject::connect(bridge, &stremio::qt::BridgeClient::showWindowRequested, mainWindow, [mainWindow]() {
                mainWindow->show();
                mainWindow->raise();
                mainWindow->requestActivate();
            });
        }
        exitCode = QGuiApplication::exec();
    }

    // Tear down AppSession strictly after Main window and Qt's render thread exit.
#if defined(Q_OS_WIN)
    uninstallWindowsCtrlHandler();
#endif
    if (imageProvider != nullptr) {
        imageProvider->detach();
    }
    if (bridge != nullptr) {
        // Forward activity still held by the picker's throttle timer so
        // the Rust shutdown flush persists the latest input, not a stale
        // tick. The flush is a no-op while locked, preserving the expired
        // timestamp unchanged.
        if (auto* picker = engine.singletonInstance<stremio::qt::ProfilePickerController*>(
                u"Stremio"_s, u"ProfilePickerController"_s)) {
            picker->flushPendingActivity();
        }
        bridge->shutdownSession();
    }
    stremio::bridge::finalize_logger_guards();

    return exitCode;
}
