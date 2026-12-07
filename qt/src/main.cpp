#include "BridgeClient.h"
#include "StremioImageProvider.h"

#include <QFont>
#include <QFontDatabase>
#include <QGuiApplication>
#include <QIcon>
#include <QQmlComponent>
#include <QQmlEngine>
#include <QQuickWindow>
#include <QSGRendererInterface>
#include <QScopedPointer>
#include <QUrl>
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
    if (imageProvider != nullptr) {
        imageProvider->detach();
    }
    if (bridge != nullptr) {
        bridge->shutdownSession();
    }

    return exitCode;
}
