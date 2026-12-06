#include <QGuiApplication>
#include <QQmlApplicationEngine>
#include <QQuickStyle>
#include <QQuickWindow>
#include <QSGRendererInterface>
#include <QtQml/QQmlExtensionPlugin>

#include <clocale>

Q_IMPORT_QML_PLUGIN(StremioPlugin)

using namespace Qt::StringLiterals;

#ifndef STREMIO_QT_VERSION
#define STREMIO_QT_VERSION "0.0.0-dev"
#endif

int main(int argc, char* argv[]) {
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
    if (qEnvironmentVariableIsEmpty("QT_QUICK_CONTROLS_STYLE")) {
        QQuickStyle::setStyle(u"Fusion"_s);
        QQuickStyle::setFallbackStyle(u"Fusion"_s);
    }

    QGuiApplication::setApplicationName(u"Stremio"_s);
    QGuiApplication::setApplicationVersion(u"" STREMIO_QT_VERSION ""_s);
    QGuiApplication::setOrganizationName(u"Stremio"_s);
    QGuiApplication::setOrganizationDomain(u"stremio.com"_s);
    QGuiApplication::setDesktopFileName(u"com.stremio.Stremio"_s);
    QGuiApplication::setQuitOnLastWindowClosed(true);

    QQmlApplicationEngine engine;
    QObject::connect(
        &engine, &QQmlApplicationEngine::objectCreationFailed, &app, []() { QCoreApplication::exit(-1); },
        Qt::QueuedConnection);

    engine.loadFromModule("Stremio", "Main");
    if (engine.rootObjects().isEmpty()) {
        return -1;
    }

    return QGuiApplication::exec();
}
