#include "window_link.hpp"

#include <QGuiApplication>
#include <QQuickWindow>
#include <cstring>
#include <wayland-client.h>

#include "xdg-foreign.h"

namespace {

void onGlobal(void *data, wl_registry *registry, uint32_t name, const char *interface, uint32_t)
{
    if (std::strcmp(interface, zxdg_importer_v2_interface.name) == 0) {
        *static_cast<zxdg_importer_v2 **>(data) = static_cast<zxdg_importer_v2 *>(
            wl_registry_bind(registry, name, &zxdg_importer_v2_interface, 1));
    }
}

void onGlobalRemove(void *, wl_registry *, uint32_t) {}

constexpr wl_registry_listener registryListener{onGlobal, onGlobalRemove};

// Sur une file à part : attendre la réponse du compositeur ne fait pas traiter à Qt des
// évènements au milieu d'un autre.
zxdg_importer_v2 *findImporter(wl_display *display)
{
    zxdg_importer_v2 *importer = nullptr;
    wl_event_queue *queue = wl_display_create_queue(display);
    auto *wrapper = static_cast<wl_display *>(wl_proxy_create_wrapper(display));
    wl_proxy_set_queue(reinterpret_cast<wl_proxy *>(wrapper), queue);
    wl_registry *registry = wl_display_get_registry(wrapper);
    wl_proxy_wrapper_destroy(wrapper);
    wl_registry_add_listener(registry, &registryListener, &importer);
    wl_display_roundtrip_queue(display, queue);
    wl_registry_destroy(registry);
    if (importer)
        wl_proxy_set_queue(reinterpret_cast<wl_proxy *>(importer), nullptr);
    wl_event_queue_destroy(queue);
    return importer;
}

void attach(QWindow *window, const QByteArray &handle)
{
    auto *wayland = qGuiApp->nativeInterface<QNativeInterface::QWaylandApplication>();
    if (!wayland)
        return;
    static zxdg_importer_v2 *importer = findImporter(wayland->display());
    if (!importer)
        return;
    zxdg_imported_v2 *parent = zxdg_importer_v2_import_toplevel(importer, handle.constData());
    zxdg_imported_v2_set_parent_of(parent, reinterpret_cast<wl_surface *>(window->winId()));
    // Détruire le lien détacherait la fenêtre : il dure autant qu'elle.
    QObject::connect(window, &QObject::destroyed, [parent] { zxdg_imported_v2_destroy(parent); });
}

} // namespace

int WindowLink::modifiers() const
{
    return QGuiApplication::queryKeyboardModifiers().toInt();
}

void WindowLink::itemChange(ItemChange change, const ItemChangeData &data)
{
    if (change == ItemSceneChange && data.window)
        data.window->installEventFilter(this);
    QQuickItem::itemChange(change, data);
}

bool WindowLink::eventFilter(QObject *object, QEvent *event)
{
    // Au premier « expose », la surface a son rôle mais rien n'est encore affiché : le
    // compositeur place la fenêtre en connaissant déjà son parent.
    if (event->type() == QEvent::Expose) {
        object->removeEventFilter(this);
        if (!m_foreignParent.isEmpty())
            attach(static_cast<QWindow *>(object), m_foreignParent.toUtf8());
    }
    return false;
}
