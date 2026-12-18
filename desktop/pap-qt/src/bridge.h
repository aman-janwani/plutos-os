// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Plutos OS contributors.
//
// The PAP accessibility bridge: one scene and ring per top-level window, on
// the app's own Wayland connection. See bridge.cpp.
#ifndef PAP_QT_BRIDGE_H
#define PAP_QT_BRIDGE_H

#include "ring.h"
#include "tree.h"

#include <QtGui/qaccessiblebridge.h>
#include <QByteArray>
#include <QObject>
#include <QPointer>
#include <QTimer>
#include <QWindow>

#include <deque>
#include <map>

struct wl_display;
struct plutos_agent_provider_v1;
struct plutos_agent_scene_v1;
struct Plutos__Pap__V1__Invoke;

namespace pap {

class Bridge;

// One window's tree, published over its own ring.
class Scene : public QObject {
public:
    Scene(Bridge *bridge, QWindow *window, plutos_agent_scene_v1 *scene, const pap_ring &ring);
    ~Scene() override;

    // Destroys the Wayland object: no more events, nothing more written.
    void teardown();
    bool observed() const { return m_on; }
    // Something in the app changed: walk again soon, if observed.
    void changed();

    // From the scene's Wayland events.
    void onObserved(bool on);
    void onInvoke(const QByteArray &payload);

private:
    struct Queued {
        QByteArray frame;
        bool part;
        quint64 seq;
    };
    struct Ran {
        int status;
        QString message;
    };

    void refresh();
    void update();
    void flush();
    void push(const Body &b);
    void queueSnapshot();
    void runInvokes();
    void handle(const QByteArray &payload);
    void answer(quint64 requestId, int status, quint64 resultSeq, const QString &message);
    Ran runStandard(quint32 action, quint64 node, const struct Plutos__Pap__V1__Invoke *inv);
    Ran runAppVerb(quint32 action, bool hasNode, const struct Plutos__Pap__V1__Invoke *inv);
    bool insideSeeOnly(quint64 node) const;
    void repaint();

    Bridge *m_bridge;
    QPointer<QWindow> m_window;
    plutos_agent_scene_v1 *m_scene;
    pap_ring m_ring;
    bool m_dead = false;

    bool m_on = false;
    // A snapshot is due (newly observed, or a frame was dropped).
    bool m_behind = true;
    quint64 m_seq = 0;
    quint64 m_written = 0;
    std::deque<Queued> m_queue;
    qint64 m_queuedBytes = 0;

    Tree m_sent; // the tree as the consumer has it, or will once the queue is written
    Encoder m_enc;
    Ids m_ids;
    VerbIndex m_verbs;

    std::deque<QByteArray> m_pending; // invokes not yet run
    QTimer m_walkTimer;
    QTimer m_retryTimer;
    QTimer m_pollTimer;
    QTimer m_invokeTimer;
};

class Bridge : public QObject, public QAccessibleBridge {
public:
    Bridge();
    ~Bridge() override;

    void setRootObject(QAccessibleInterface *root) override;
    void notifyAccessibilityUpdate(QAccessibleEvent *event) override;
    bool eventFilter(QObject *watched, QEvent *event) override;

    // An accessibility event anywhere in the app.
    void accessibilityEvent(QAccessibleEvent *event);
    // A scene is observed.
    void observing();
    void flushDisplay();

private:
    bool start();
    void sync();
    void drop(QWindow *window);
    void windowDestroyed(QObject *object);
    void shutdown();

    bool m_tried = false;
    bool m_down = false;
    wl_display *m_display = nullptr;
    plutos_agent_provider_v1 *m_provider = nullptr;
    std::map<QWindow *, QPointer<Scene>> m_scenes;
    QTimer m_syncTimer;
};

// True while a walk runs: the accessibility events it causes are its own.
extern bool g_walking;

} // namespace pap

#endif
