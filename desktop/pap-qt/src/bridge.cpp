// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 Plutos OS contributors.
//
// The PAP bridge: Qt's accessibility tree to plutos_agent_v1.
//
// - It runs only on the Qt it was built for (it calls Qt's private
//   virtuals; one line on stderr says so otherwise), only on Wayland, and
//   only where the compositor offers plutos_agent_provider_v1; anywhere else
//   it does nothing at all.
// - Each top-level window (an xdg_toplevel, never a popup) gets a scene and
//   a sealed memfd ring (ring.c) of PLUTOS_PAP_RING_BYTES (256 KiB by
//   default). At most 16 scenes: a window past that publishes nothing.
// - Nothing is walked, encoded or written while the scene is not observed.
//   Observed, the first frame is a snapshot (in parts); after that each
//   change is a field-level diff, typing a text delta. A change is noticed
//   from Qt's accessibility events (an update handler, chained to the one
//   before it or to the platform's), and by a slow walk every
//   PLUTOS_PAP_QT_POLL_MS (500 ms by default; 0 turns it off) for anything
//   that sends none.
// - After frames are written, commit(seq) goes to the compositor and the
//   window is asked to paint, so the seq is latched with the picture that
//   shows it. Snapshot parts wait for room in the ring (Full) and are
//   retried; a diff that finds no room is dropped, the ring says resync, and
//   a snapshot follows.
// - Invokes run on the GUI thread from the event loop, never inside a
//   Wayland callback. One whose deadline has passed is answered refused
//   "late" and never run. A standard verb needs a node that offers it now
//   and is enabled; an app verb takes no node and its declared params only.
//   A press of a button clicks it at once (QAbstractButton::click, not the
//   delayed animateClick of Qt's press action). Expand and collapse go to a
//   tree item's QTreeView; scroll_by to Qt's scroll actions, a step each
//   way it asks. An invoke that does not decode is refused "bad request".
//   An app verb's papInvoke gets the invoke's change id when it takes a
//   third argument. A secure field's value is
//   never set. Nothing moves the pointer or takes keyboard focus from
//   another window. An invoke that comes while nobody observes is not run:
//   there would be no ring to answer on.
// - Observed, Qt's accessibility is turned on in process (QAccessible::
//   setActive; Qt's AT-SPI service is not started by it), since Qt Quick
//   controls give their items roles and password state only then.
// - Secrets: see tree.cpp. A secure node's value, caret and text are never
//   read, so they can never be written. Password fields are noted, observed
//   or not, when a window gets its scene (a pass over its QObjects, making
//   no accessible interface but for a secret), as they show, and when they
//   get focus, a key or input-method text: so one shown as plain text later
//   stays secure, and so does any password someone typed. Only a field made
//   a password and shown as plain text again by the app alone, while nobody
//   observes and without showing or being typed in, is not caught: Qt says
//   nothing when a line edit's echo mode changes.
//
// App verbs are answered by the object that declares them (tree.cpp) with
// a slot papInvoke(QString id, QString paramsJson) -> QString: "" or "done"
// when done, "refused: why" or "failed: why" otherwise.
//
// PLUTOS_PAP_QT_DEBUG=1 prints what the bridge does (never any text of the
// app) on stderr.
#include "bridge.h"

#include "pap.pb-c.h"
#include "plutos-agent-v1-client-protocol.h"

#include <QAccessible>
#include <QCoreApplication>
#include <QDateTime>
#include <QElapsedTimer>
#include <QGuiApplication>
#include <QJsonDocument>
#include <QJsonObject>
#include <QMetaObject>
#include <QTreeView>
#include <QtGui/qevent.h>
#include <QtGui/qguiapplication_platform.h>
#include <qpa/qplatformaccessibility.h>
#include <qpa/qplatformintegration.h>
#include <qpa/qplatformnativeinterface.h>
#include <private/qguiapplication_p.h>

#include <wayland-client.h>

#include <cmath>
#include <cstdio>
#include <cstring>
#include <memory>

namespace pap {

bool g_walking = false;

namespace {

bool debugOn()
{
    static const bool on = qEnvironmentVariableIsSet("PLUTOS_PAP_QT_DEBUG");
    return on;
}

#define PAP_DEBUG(...)                                                                             \
    do {                                                                                           \
        if (debugOn()) {                                                                           \
            fprintf(stderr, "pap-qt: " __VA_ARGS__);                                               \
            fputc('\n', stderr);                                                                   \
        }                                                                                          \
    } while (0)

constexpr int MAX_SCENES = 16;
constexpr int RETRY_MS = 20;

enum : int { DONE = 1, REFUSED = 2, FAILED = 3 };

size_t ringBytes()
{
    bool ok = false;
    const qint64 v = qEnvironmentVariable("PLUTOS_PAP_RING_BYTES").toLongLong(&ok);
    return ok && pap_ring_valid_size(size_t(v)) ? size_t(v) : PAP_RING_DEFAULT_BYTES;
}

int pollMs()
{
    bool ok = false;
    const int v = qEnvironmentVariableIntValue("PLUTOS_PAP_QT_POLL_MS", &ok);
    return ok && v >= 0 && v <= 60000 ? v : 500;
}

Bridge *g_bridge = nullptr;
QAccessible::UpdateHandler g_previous = nullptr;

// Every accessibility event of the app passes here, then on as before.
void updateHandler(QAccessibleEvent *event)
{
    if (g_bridge)
        g_bridge->accessibilityEvent(event);
    if (g_previous) {
        g_previous(event);
        return;
    }
    // What QAccessible::updateAccessibility does when no handler is set.
    if (QPlatformIntegration *pi = QGuiApplicationPrivate::platformIntegration())
        if (QPlatformAccessibility *pa = pi->accessibility())
            pa->notifyAccessibilityUpdate(event);
}

// Scene events.
void sceneObserved(void *data, plutos_agent_scene_v1 *, uint32_t on, const char *)
{
    static_cast<Scene *>(data)->onObserved(on != 0);
}

void sceneInvoke(void *data, plutos_agent_scene_v1 *, wl_array *payload)
{
    static_cast<Scene *>(data)->onInvoke(
        QByteArray(static_cast<const char *>(payload->data), qsizetype(payload->size)));
}

void sceneTeachAnchor(void *, plutos_agent_scene_v1 *, uint32_t, uint32_t, uint32_t)
{
    // Teaching marks are drawn by the shell; nothing to do here.
}

const plutos_agent_scene_v1_listener *sceneListener()
{
    static plutos_agent_scene_v1_listener l = [] {
        plutos_agent_scene_v1_listener x{};
        x.observed = sceneObserved;
        x.invoke = sceneInvoke;
        x.teach_anchor = sceneTeachAnchor;
        return x;
    }();
    return &l;
}

// The registry, read once on a queue of our own.
struct Globals {
    uint32_t provider = 0;
};

void registryGlobal(void *data, wl_registry *, uint32_t name, const char *interface, uint32_t version)
{
    if (strcmp(interface, plutos_agent_provider_v1_interface.name) == 0 && version >= 1)
        static_cast<Globals *>(data)->provider = name;
}

void registryRemove(void *, wl_registry *, uint32_t) {}

const wl_registry_listener registryListener = {registryGlobal, registryRemove};

const char *verbName(quint32 v)
{
    static const char *names[] = {"",       "press",  "focus",           "set_value", "select",
                                  "expand", "collapse", "scroll_into_view", "scroll_by", "context_menu"};
    return v <= 9 ? names[v] : "verb";
}

// The param `name` of an invoke, or null.
const Plutos__Pap__V1__ParamValue *param(const Plutos__Pap__V1__Invoke *inv, const char *name)
{
    for (size_t i = 0; i < inv->n_params; ++i)
        if (inv->params[i]->name && strcmp(inv->params[i]->name, name) == 0)
            return inv->params[i];
    return nullptr;
}

// Field 1 (request_id, a varint) of an Invoke that did not decode; 0 when
// it can't be read.
quint64 requestIdOf(const QByteArray &b)
{
    const auto *p = reinterpret_cast<const uchar *>(b.constData());
    const qsizetype n = b.size();
    qsizetype i = 0;
    const auto varint = [&](quint64 *out) {
        quint64 v = 0;
        for (int shift = 0; shift < 64 && i < n; shift += 7) {
            const uchar c = p[i++];
            v |= quint64(c & 0x7f) << shift;
            if (!(c & 0x80)) {
                *out = v;
                return true;
            }
        }
        return false;
    };
    while (i < n) {
        quint64 key = 0, v = 0;
        if (!varint(&key))
            return 0;
        switch (key & 7) {
        case 0:
            if (!varint(&v))
                return 0;
            if ((key >> 3) == 1)
                return v;
            break;
        case 1:
            i += 8;
            break;
        case 2:
            if (!varint(&v) || v > quint64(n - i))
                return 0;
            i += qsizetype(v);
            break;
        case 5:
            i += 4;
            break;
        default:
            return 0;
        }
    }
    return 0;
}

} // namespace

// ---------------------------------------------------------------------------
// Scene
// ---------------------------------------------------------------------------

Scene::Scene(Bridge *bridge, QWindow *window, plutos_agent_scene_v1 *scene, const pap_ring &ring)
    : QObject(bridge), m_bridge(bridge), m_window(window), m_scene(scene), m_ring(ring)
{
    plutos_agent_scene_v1_add_listener(m_scene, sceneListener(), this);
    // The features first: rings never carry a hello.
    plutos_agent_scene_v1_hello(m_scene, "text_delta,snapshot_parts");
    plutos_agent_scene_v1_set_ring(m_scene, m_ring.memfd, m_ring.wake, uint32_t(m_ring.size));
    // The request holds its own copy of the fd; the mapping stays.
    pap_ring_close_memfd(&m_ring);

    m_walkTimer.setSingleShot(true);
    m_walkTimer.setInterval(0);
    connect(&m_walkTimer, &QTimer::timeout, this, &Scene::refresh);
    m_retryTimer.setSingleShot(true);
    m_retryTimer.setInterval(RETRY_MS);
    connect(&m_retryTimer, &QTimer::timeout, this, &Scene::flush);
    m_pollTimer.setInterval(pollMs());
    connect(&m_pollTimer, &QTimer::timeout, this, &Scene::refresh);
    m_invokeTimer.setSingleShot(true);
    m_invokeTimer.setInterval(0);
    connect(&m_invokeTimer, &QTimer::timeout, this, &Scene::runInvokes);
    g_walking = true;
    QElapsedTimer t;
    t.start();
    const int objects = markSecure(window);
    const qint64 us = t.nsecsElapsed() / 1000;
    if (qEnvironmentVariableIsSet("PLUTOS_PAP_QT_MEASURE")) {
        // A test's question: what the secure pass costs a window's show,
        // now and the first version's way (which it runs only for this).
        t.restart();
        const int nodes = markSecureByAccessibleWalk(window);
        fprintf(stderr,
                "pap-qt: measure: secure pass on show: %d objects in %lld us; the accessible walk: %d nodes "
                "in %lld us\n",
                objects, (long long)us, nodes, (long long)(t.nsecsElapsed() / 1000));
    }
    g_walking = false;
    PAP_DEBUG("scene made, ring %zu bytes", m_ring.size);
}

Scene::~Scene()
{
    // The Wayland object goes in teardown(), while the display is alive;
    // here only the memory.
    pap_ring_destroy(&m_ring);
}

void Scene::teardown()
{
    if (m_dead)
        return;
    m_dead = true;
    m_on = false;
    m_walkTimer.stop();
    m_retryTimer.stop();
    m_pollTimer.stop();
    m_invokeTimer.stop();
    m_queue.clear();
    m_pending.clear();
    if (m_scene) {
        plutos_agent_scene_v1_destroy(m_scene);
        m_scene = nullptr;
    }
    PAP_DEBUG("scene gone");
}

void Scene::changed()
{
    if (m_on && !m_dead && !m_walkTimer.isActive())
        m_walkTimer.start();
}

void Scene::onObserved(bool on)
{
    if (m_dead)
        return;
    PAP_DEBUG("observed %d", int(on));
    m_on = on;
    if (on)
        m_bridge->observing();
    // Whatever is queued was for a consumer that no longer waits for it;
    // observed again, the whole tree comes first.
    m_queue.clear();
    m_queuedBytes = 0;
    m_behind = true;
    if (on) {
        if (m_pollTimer.interval() > 0)
            m_pollTimer.start();
        m_walkTimer.start();
    } else {
        m_pollTimer.stop();
        m_walkTimer.stop();
        m_retryTimer.stop();
    }
}

void Scene::onInvoke(const QByteArray &payload)
{
    if (m_dead)
        return;
    m_pending.push_back(payload);
    if (!m_invokeTimer.isActive())
        m_invokeTimer.start();
}

// Walks the window and queues what changed (a diff, or nothing while a
// snapshot is due); does not write.
void Scene::update()
{
    if (!m_on || m_dead || !m_window)
        return;
    g_walking = true;
    Tree now = walk(m_window, m_ids, m_verbs);
    g_walking = false;
    // A diff can't name a new root: the window's root object was replaced,
    // so the whole tree goes again, after what is queued.
    if (!m_behind && now.root != m_sent.root)
        m_behind = true;
    if (!m_behind) {
        std::vector<Body> bodies = m_enc.diff(m_sent, now);
        if (m_enc.full()) {
            // The string table is full (or a frame came out too big): the
            // stream starts again with a snapshot.
            PAP_DEBUG("string table full: resync");
            m_queue.clear();
            m_queuedBytes = 0;
            m_behind = true;
        } else {
            for (const Body &b : bodies)
                push(b);
        }
    }
    m_sent = std::move(now);
}

void Scene::refresh()
{
    update();
    flush();
}

void Scene::push(const Body &b)
{
    const quint64 base = m_seq;
    ++m_seq;
    QByteArray f = frame(b.kind, m_seq, base, b.bytes);
    m_queuedBytes += f.size();
    m_queue.push_back(Queued{std::move(f), b.part, m_seq});
}

void Scene::queueSnapshot()
{
    if (!m_sent.root)
        return;
    std::vector<Body> bodies = m_enc.snapshot(m_sent);
    if (m_enc.full()) {
        // A tree too big to send whole is not sent at all (fail closed): the
        // helper reads the window another way.
        PAP_DEBUG("snapshot too big: not published");
        return;
    }
    bool first = true;
    for (const Body &b : bodies) {
        const quint64 base = first ? 0 : m_seq;
        first = false;
        ++m_seq;
        QByteArray f = frame(b.kind, m_seq, base, b.bytes);
        m_queuedBytes += f.size();
        m_queue.push_back(Queued{std::move(f), true, m_seq});
    }
    m_behind = false;
    PAP_DEBUG("snapshot queued: %zu frames to seq %llu", bodies.size(), (unsigned long long)m_seq);
}

void Scene::flush()
{
    if (!m_on || m_dead)
        return;
    bool wrote = false;
    bool dropped = false;
    // What is queued, then (once the queue is empty) a snapshot that was
    // waiting for it; never right after a drop, while the ring is full.
    for (int pass = 0; pass < 2 && !dropped; ++pass) {
        if (m_behind && m_queue.empty())
            queueSnapshot();
        while (!m_queue.empty()) {
            Queued &q = m_queue.front();
            const pap_ring_outcome o = q.part
                ? pap_ring_write_part(&m_ring, q.frame.constData(), size_t(q.frame.size()))
                : pap_ring_write(&m_ring, q.frame.constData(), size_t(q.frame.size()));
            if (o == PAP_RING_WRITTEN) {
                m_written = q.seq;
                m_queuedBytes -= q.frame.size();
                m_queue.pop_front();
                wrote = true;
                continue;
            }
            if (o == PAP_RING_FULL)
                break;
            // Dropped: the ring says resync; a snapshot follows.
            PAP_DEBUG("frame %llu dropped: resync", (unsigned long long)q.seq);
            m_queue.clear();
            m_queuedBytes = 0;
            m_behind = true;
            dropped = true;
            break;
        }
        if (!m_queue.empty() || !m_behind)
            break;
    }
    // A consumer that never drains doesn't make the app hold more and more.
    if (m_queuedBytes > qint64(m_ring.size) * 16) {
        PAP_DEBUG("queue over %zu bytes: resync", m_ring.size * 16);
        m_queue.clear();
        m_queuedBytes = 0;
        m_behind = true;
        dropped = true;
    }
    if (wrote && m_scene) {
        // The frames up to m_written belong to the next drawn frame.
        plutos_agent_scene_v1_commit(m_scene, uint32_t(m_written >> 32), uint32_t(m_written));
        repaint();
        m_bridge->flushDisplay();
    }
    // Parts wait for room; after a drop the snapshot is queued next time.
    if (!m_queue.empty() || dropped)
        m_retryTimer.start();
}

void Scene::repaint()
{
    if (!m_window)
        return;
    QObject *root = nullptr;
    if (QAccessibleInterface *iface = m_window->accessibleRoot())
        root = iface->object();
    // A widget's or a Quick window's update() paints and commits the
    // surface; any other window gets an update request.
    for (QObject *o : {root, static_cast<QObject *>(m_window.data())}) {
        if (o && o->metaObject()->indexOfMethod("update()") >= 0) {
            QMetaObject::invokeMethod(o, "update", Qt::DirectConnection);
            return;
        }
    }
    m_window->requestUpdate();
}

void Scene::runInvokes()
{
    QPointer<Scene> self(this);
    while (self && !m_dead && !m_pending.empty()) {
        const QByteArray p = m_pending.front();
        m_pending.pop_front();
        handle(p);
    }
}

void Scene::answer(quint64 requestId, int status, quint64 resultSeq, const QString &message)
{
    push(Encoder::invokeResult(requestId, status, resultSeq, message));
}

void Scene::handle(const QByteArray &payload)
{
    std::unique_ptr<Plutos__Pap__V1__Invoke, void (*)(Plutos__Pap__V1__Invoke *)> inv(
        plutos__pap__v1__invoke__unpack(nullptr, size_t(payload.size()),
                                        reinterpret_cast<const uint8_t *>(payload.constData())),
        [](Plutos__Pap__V1__Invoke *m) { plutos__pap__v1__invoke__free_unpacked(m, nullptr); });
    if (!inv) {
        // Answered, so the consumer doesn't wait out its timeout: with the
        // request id if field 1 can be read, else 0.
        if (m_on && !m_dead) {
            if (m_behind && m_queue.empty())
                queueSnapshot();
            answer(requestIdOf(payload), REFUSED, 0, QStringLiteral("bad request"));
            flush();
        }
        return;
    }
    const quint64 id = inv->request_id;
    // Unobserved there is no ring to answer on: never run what can't be
    // answered.
    if (!m_on || m_dead)
        return;
    const quint64 now = quint64(QDateTime::currentMSecsSinceEpoch());
    if (now > inv->deadline_unix_ms) {
        PAP_DEBUG("invoke %llu late", (unsigned long long)id);
        if (m_behind && m_queue.empty())
            queueSnapshot();
        answer(id, REFUSED, 0, QStringLiteral("late"));
        flush();
        return;
    }
    // The tree as it is now, so the checks below see what the app shows.
    update();
    if (m_behind && m_queue.empty())
        queueSnapshot();
    const quint64 before = m_seq;

    QPointer<Scene> self(this);
    Ran r{REFUSED, QStringLiteral("Unknown action.")};
    const quint32 action = inv->action;
    if (action >= PRESS && action <= CONTEXT_MENU)
        r = runStandard(action, inv->has_node ? inv->node : 0, inv.get());
    else if (action >= FIRST_APP_VERB)
        r = runAppVerb(action, inv->has_node, inv.get());
    // The app's code ran: it may have closed the window.
    if (!self || m_dead || !m_on)
        return;
    update();
    if (m_behind && m_queue.empty())
        queueSnapshot();
    const quint64 resultSeq = r.status == DONE && m_seq > before ? m_seq : 0;
    PAP_DEBUG("invoke %llu action %u: status %d, result seq %llu", (unsigned long long)id, action, r.status,
              (unsigned long long)resultSeq);
    answer(id, r.status, resultSeq, r.message);
    flush();
}

bool Scene::insideSeeOnly(quint64 node) const
{
    for (quint64 n = node; n; n = m_sent.parent.value(n, 0)) {
        auto it = m_sent.nodes.constFind(n);
        if (it != m_sent.nodes.constEnd() && (it->states & SEE_ONLY))
            return true;
    }
    return false;
}

Scene::Ran Scene::runStandard(quint32 action, quint64 node, const Plutos__Pap__V1__Invoke *inv)
{
    const auto refused = [](const QString &why) { return Ran{REFUSED, why}; };
    if (!node)
        return refused(QStringLiteral("A standard verb needs a node."));
    auto it = m_sent.nodes.constFind(node);
    if (it == m_sent.nodes.constEnd())
        return refused(QStringLiteral("I can't find that on screen."));
    const Node &n = it.value();
    if (!n.actions.contains(action))
        return refused(QStringLiteral("The node has no %1.").arg(QLatin1String(verbName(action))));
    if (!(n.states & ENABLED))
        return refused(QStringLiteral("The node is disabled."));
    if (insideSeeOnly(node))
        return refused(QStringLiteral("This part can be read but not used."));
    // Params: set_value takes `value`, scroll_by `dx` and `dy`; the others
    // take none.
    for (size_t i = 0; i < inv->n_params; ++i) {
        const char *name = inv->params[i]->name ? inv->params[i]->name : "";
        const bool known = (action == SET_VALUE && strcmp(name, "value") == 0)
            || (action == SCROLL_BY && (strcmp(name, "dx") == 0 || strcmp(name, "dy") == 0));
        if (!known)
            return refused(QStringLiteral("Unknown param %1.").arg(QString::fromUtf8(name).left(40)));
    }
    QAccessibleInterface *iface = QAccessible::accessibleInterface(m_ids.qtFor(node));
    if (!iface || !iface->isValid())
        return refused(QStringLiteral("I can't find that on screen."));
    QAccessibleActionInterface *ai = iface->actionInterface();
    const QStringList names = ai ? ai->actionNames() : QStringList();
    QObject *obj = iface->object();
    const QAccessible::Role role = iface->role();

    switch (action) {
    case PRESS: {
        const bool button = role == QAccessible::Button || role == QAccessible::CheckBox
            || role == QAccessible::RadioButton;
        if (button && obj && obj->inherits("QAbstractButton")
            && QMetaObject::invokeMethod(obj, "click", Qt::DirectConnection))
            return Ran{DONE, {}};
        if (names.contains(QAccessibleActionInterface::pressAction()))
            ai->doAction(QAccessibleActionInterface::pressAction());
        else if (names.contains(QAccessibleActionInterface::toggleAction()))
            ai->doAction(QAccessibleActionInterface::toggleAction());
        else
            return refused(QStringLiteral("The node has no press."));
        return Ran{DONE, {}};
    }
    case FOCUS:
        // Focus inside the window only: focusing the window itself would ask
        // the compositor to activate it, taking focus from the student.
        if (node == m_sent.root || role == QAccessible::Window
            || !names.contains(QAccessibleActionInterface::setFocusAction()))
            return refused(QStringLiteral("It can't take focus."));
        ai->doAction(QAccessibleActionInterface::setFocusAction());
        return Ran{DONE, {}};
    case SET_VALUE: {
        if (n.secure() || everSecure(n.qt))
            return refused(QStringLiteral("A secure field's value is never set."));
        const Plutos__Pap__V1__ParamValue *v = param(inv, "value");
        if (!v)
            return refused(QStringLiteral("Missing param value."));
        if (QAccessibleValueInterface *vi = iface->valueInterface();
            vi && role != QAccessible::EditableText && role != QAccessible::ComboBox) {
            double d = 0;
            bool ok = false;
            if (v->value_case == PLUTOS__PAP__V1__PARAM_VALUE__VALUE_NUMBER) {
                d = v->number;
                ok = std::isfinite(d);
            } else if (v->value_case == PLUTOS__PAP__V1__PARAM_VALUE__VALUE_TEXT) {
                d = QString::fromUtf8(v->text).toDouble(&ok);
            }
            if (!ok)
                return refused(QStringLiteral("Param value is not a number."));
            vi->setCurrentValue(QVariant(d));
            return Ran{DONE, {}};
        }
        QString text;
        if (v->value_case == PLUTOS__PAP__V1__PARAM_VALUE__VALUE_TEXT)
            text = QString::fromUtf8(v->text);
        else if (v->value_case == PLUTOS__PAP__V1__PARAM_VALUE__VALUE_NUMBER && std::isfinite(v->number))
            text = QString::number(v->number);
        else
            return refused(QStringLiteral("Param value is not a string."));
        iface->setText(QAccessible::Value, text);
        return Ran{DONE, {}};
    }
    case SELECT: {
#if QT_VERSION >= QT_VERSION_CHECK(6, 5, 0)
        if (QAccessibleInterface *p = iface->parent()) {
            if (QAccessibleSelectionInterface *sel = p->selectionInterface()) {
                sel->clear();
                sel->select(iface);
                return Ran{DONE, {}};
            }
        }
#endif
        if (!iface->state().selected && names.contains(QAccessibleActionInterface::toggleAction()))
            ai->doAction(QAccessibleActionInterface::toggleAction());
        return Ran{DONE, {}};
    }
    case EXPAND:
    case COLLAPSE: {
        // A tree item's cell has no object of its own: its tree view is up
        // the parents. The item is found where the cell is, in the view.
        QTreeView *view = nullptr;
        for (QAccessibleInterface *p = iface; p && !view; p = p->parent())
            view = qobject_cast<QTreeView *>(p->object());
        if (!view)
            return refused(QStringLiteral("The node has no %1.").arg(QLatin1String(verbName(action))));
        const QModelIndex index = view->indexAt(view->viewport()->mapFromGlobal(iface->rect().center()));
        if (!index.isValid())
            return refused(QStringLiteral("I can't find that on screen."));
        if (action == EXPAND)
            view->expand(index);
        else
            view->collapse(index);
        return Ran{DONE, {}};
    }
    case SCROLL_BY: {
        // Qt's scroll actions are steps: one step each way the params say.
        double d[2] = {0, 0};
        const char *axes[2] = {"dx", "dy"};
        for (int k = 0; k < 2; ++k) {
            const Plutos__Pap__V1__ParamValue *v = param(inv, axes[k]);
            if (!v || v->value_case != PLUTOS__PAP__V1__PARAM_VALUE__VALUE_NUMBER || !std::isfinite(v->number))
                return refused(QStringLiteral("Param %1 is not a number.").arg(QLatin1String(axes[k])));
            d[k] = v->number;
        }
        QStringList steps;
        if (d[0] < 0)
            steps << QAccessibleActionInterface::scrollLeftAction();
        if (d[0] > 0)
            steps << QAccessibleActionInterface::scrollRightAction();
        if (d[1] < 0)
            steps << QAccessibleActionInterface::scrollUpAction();
        if (d[1] > 0)
            steps << QAccessibleActionInterface::scrollDownAction();
        for (const QString &a : steps)
            if (!names.contains(a))
                return refused(QStringLiteral("It can't scroll that way."));
        for (const QString &a : steps)
            ai->doAction(a);
        return Ran{DONE, {}};
    }
    case CONTEXT_MENU: {
        // A menu may run an event loop of its own: open it from the event
        // loop, so the answer never waits for it to close.
        const QAccessible::Id qt = n.qt;
        QTimer::singleShot(0, this, [qt] {
            QAccessibleInterface *i = QAccessible::accessibleInterface(qt);
            if (i && i->isValid() && i->actionInterface())
                i->actionInterface()->doAction(QAccessibleActionInterface::showMenuAction());
        });
        return Ran{DONE, {}};
    }
    default:
        return refused(QStringLiteral("The node has no %1.").arg(QLatin1String(verbName(action))));
    }
}

Scene::Ran Scene::runAppVerb(quint32 action, bool hasNode, const Plutos__Pap__V1__Invoke *inv)
{
    const auto refused = [](const QString &why) { return Ran{REFUSED, why}; };
    const Verb *verb = nullptr;
    for (const Verb &v : m_sent.verbs)
        if (v.index == action)
            verb = &v;
    if (!verb)
        return refused(QStringLiteral("Unknown verb."));
    if (hasNode)
        return refused(QStringLiteral("An app verb takes no node."));
    QObject *handler = m_sent.verbHandler;
    if (!handler)
        return refused(QStringLiteral("Unknown verb."));
    // Only the declared params, each of its kind.
    QJsonObject args;
    for (size_t i = 0; i < inv->n_params; ++i) {
        const Plutos__Pap__V1__ParamValue *pv = inv->params[i];
        const QString name = QString::fromUtf8(pv->name ? pv->name : "");
        const auto spec = std::find_if(verb->params.begin(), verb->params.end(),
                                       [&](const Param &p) { return p.name == name; });
        if (spec == verb->params.end() || args.contains(name))
            return refused(QStringLiteral("Unknown param %1.").arg(name.left(40)));
        static const char *kinds[] = {"", "string", "number", "boolean", "one of", "file token"};
        const auto notA = [&] {
            return refused(QStringLiteral("Param %1 is not a %2.").arg(name, QLatin1String(kinds[spec->kind])));
        };
        switch (spec->kind) {
        case 1:
            if (pv->value_case != PLUTOS__PAP__V1__PARAM_VALUE__VALUE_TEXT)
                return notA();
            args.insert(name, QString::fromUtf8(pv->text));
            break;
        case 2:
            if (pv->value_case != PLUTOS__PAP__V1__PARAM_VALUE__VALUE_NUMBER || !std::isfinite(pv->number))
                return notA();
            args.insert(name, pv->number);
            break;
        case 3:
            if (pv->value_case != PLUTOS__PAP__V1__PARAM_VALUE__VALUE_FLAG)
                return notA();
            args.insert(name, bool(pv->flag));
            break;
        case 4: {
            if (pv->value_case != PLUTOS__PAP__V1__PARAM_VALUE__VALUE_TEXT)
                return notA();
            const QString c = QString::fromUtf8(pv->text);
            if (!spec->choices.contains(c))
                return refused(QStringLiteral("Param %1 is not one of its choices.").arg(name));
            args.insert(name, c);
            break;
        }
        case 5:
            if (pv->value_case != PLUTOS__PAP__V1__PARAM_VALUE__VALUE_FILE_TOKEN)
                return notA();
            args.insert(name, QString::fromUtf8(pv->file_token));
            break;
        default:
            return notA();
        }
    }
    for (const Param &p : verb->params)
        if (!args.contains(p.name))
            return refused(QStringLiteral("Missing param %1.").arg(p.name));

    QString said;
    const QString json = QString::fromUtf8(QJsonDocument(args).toJson(QJsonDocument::Compact));
    // The change id (undo groups by task) goes to a papInvoke that takes it.
    const QString changeId = QString::fromUtf8(inv->change_id ? inv->change_id : "").left(64);
    bool ok;
    if (handler->metaObject()->indexOfMethod("papInvoke(QString,QString,QString)") >= 0)
        ok = QMetaObject::invokeMethod(handler, "papInvoke", Qt::DirectConnection, Q_RETURN_ARG(QString, said),
                                       Q_ARG(QString, verb->id), Q_ARG(QString, json), Q_ARG(QString, changeId));
    else
        ok = QMetaObject::invokeMethod(handler, "papInvoke", Qt::DirectConnection, Q_RETURN_ARG(QString, said),
                                       Q_ARG(QString, verb->id), Q_ARG(QString, json));
    if (!ok)
        return Ran{FAILED, QStringLiteral("The app has no papInvoke.")};
    const QString s = said.trimmed();
    if (s.isEmpty() || s == QLatin1String("done"))
        return Ran{DONE, {}};
    if (s.startsWith(QLatin1String("refused:")))
        return Ran{REFUSED, s.mid(8).trimmed().left(512)};
    if (s.startsWith(QLatin1String("failed:")))
        return Ran{FAILED, s.mid(7).trimmed().left(512)};
    return Ran{FAILED, s.left(512)};
}

// ---------------------------------------------------------------------------
// Bridge
// ---------------------------------------------------------------------------

Bridge::Bridge()
{
    m_syncTimer.setSingleShot(true);
    m_syncTimer.setInterval(0);
    connect(&m_syncTimer, &QTimer::timeout, this, &Bridge::sync);
}

Bridge::~Bridge()
{
    if (g_bridge == this)
        g_bridge = nullptr;
}

void Bridge::setRootObject(QAccessibleInterface *)
{
    if (m_tried)
        return;
    m_tried = true;
    if (!start()) {
        PAP_DEBUG("not started: no Wayland or no plutos_agent_provider_v1");
        return;
    }
    PAP_DEBUG("started");
}

void Bridge::notifyAccessibilityUpdate(QAccessibleEvent *event)
{
    // On platforms whose accessibility passes events to bridges; on Linux
    // they come through the update handler instead.
    accessibilityEvent(event);
}

bool Bridge::start()
{
    // The plugin calls Qt's private virtuals (the native interface, the
    // platform's accessibility) laid out as in the Qt it was built with. Qt
    // loads a plugin into any newer Qt, so it runs only on that exact one.
    QByteArray runtime(qVersion());
    if (qEnvironmentVariableIsSet("PLUTOS_PAP_QT_TEST_RUNTIME_VERSION")) // tests only
        runtime = qgetenv("PLUTOS_PAP_QT_TEST_RUNTIME_VERSION");
    if (runtime != QT_VERSION_STR) {
        fprintf(stderr, "pap-qt: built for Qt %s, this app runs Qt %s: not started\n", QT_VERSION_STR,
                runtime.constData());
        return false;
    }
    if (!QGuiApplication::platformName().startsWith(QLatin1String("wayland")))
        return false;
#if QT_CONFIG(wayland)
    if (auto *app = qGuiApp ? qGuiApp->nativeInterface<QNativeInterface::QWaylandApplication>() : nullptr)
        m_display = app->display();
#else
    if (QPlatformNativeInterface *ni = QGuiApplication::platformNativeInterface())
        m_display = static_cast<wl_display *>(ni->nativeResourceForIntegration("wl_display"));
#endif
    if (!m_display)
        return false;

    // Read the globals on a queue of our own, so Qt's queue is not touched.
    wl_event_queue *queue = wl_display_create_queue(m_display);
    auto *wrapped = static_cast<wl_display *>(wl_proxy_create_wrapper(m_display));
    wl_proxy_set_queue(reinterpret_cast<wl_proxy *>(wrapped), queue);
    wl_registry *registry = wl_display_get_registry(wrapped);
    wl_proxy_wrapper_destroy(wrapped);
    Globals g;
    wl_registry_add_listener(registry, &registryListener, &g);
    wl_display_roundtrip_queue(m_display, queue);
    if (g.provider) {
        m_provider = static_cast<plutos_agent_provider_v1 *>(
            wl_registry_bind(registry, g.provider, &plutos_agent_provider_v1_interface, 1));
        // Its scenes' events are dispatched with Qt's, on the GUI thread.
        wl_proxy_set_queue(reinterpret_cast<wl_proxy *>(m_provider), nullptr);
    }
    wl_registry_destroy(registry);
    wl_event_queue_destroy(queue);
    if (!m_provider)
        return false;

    qApp->installEventFilter(this);
    g_bridge = this;
    g_previous = QAccessible::installUpdateHandler(updateHandler);
    connect(qApp, &QCoreApplication::aboutToQuit, this, &Bridge::shutdown);
    m_syncTimer.start();
    return true;
}

void Bridge::accessibilityEvent(QAccessibleEvent *event)
{
    if (g_walking || m_down)
        return;
    // Observed or not: a password field is noted as it shows, so it stays
    // secure if it is shown as plain text before anybody looks.
    if (event && event->type() == QAccessible::ObjectShow)
        markIfSecure(event->object());
    for (auto &[w, s] : m_scenes)
        if (s && s->observed())
            s->changed();
}

void Bridge::flushDisplay()
{
    if (m_display && !m_down)
        wl_display_flush(m_display);
}

bool Bridge::eventFilter(QObject *watched, QEvent *event)
{
    switch (event->type()) {
    case QEvent::FocusIn:
    case QEvent::KeyPress:
    case QEvent::InputMethod:
        // A field that is a password while someone types in it is noted
        // then, even one that became a password after it showed.
        if (!watched->isWindowType())
            markIfSecure(watched);
        break;
    case QEvent::Expose:
    case QEvent::Show:
        if (watched->isWindowType() && !m_down && m_provider)
            m_syncTimer.start();
        break;
    case QEvent::Hide:
        if (watched->isWindowType())
            drop(static_cast<QWindow *>(watched));
        break;
    case QEvent::PlatformSurface:
        if (watched->isWindowType()
            && static_cast<QPlatformSurfaceEvent *>(event)->surfaceEventType()
                == QPlatformSurfaceEvent::SurfaceAboutToBeDestroyed)
            drop(static_cast<QWindow *>(watched));
        break;
    default:
        break;
    }
    return false;
}

void Bridge::sync()
{
    if (m_down || !m_provider)
        return;
    QPlatformNativeInterface *ni = QGuiApplication::platformNativeInterface();
    if (!ni)
        return;
    for (QWindow *w : QGuiApplication::topLevelWindows()) {
        if (m_scenes.count(w) || int(m_scenes.size()) >= MAX_SCENES)
            continue;
        // A window of its own (an xdg_toplevel): never a popup, a tooltip or
        // a subsurface, which may not publish.
        const Qt::WindowType type = w->type();
        if ((type != Qt::Window && type != Qt::Dialog) || w->parent() || !w->isVisible() || !w->isExposed()
            || !w->handle())
            continue;
        auto *surface = static_cast<wl_surface *>(ni->nativeResourceForWindow("surface", w));
        if (!surface || !ni->nativeResourceForWindow("xdg_toplevel", w))
            continue;
        pap_ring ring;
        if (pap_ring_create(&ring, ringBytes()) != 0) {
            PAP_DEBUG("no ring");
            continue;
        }
        plutos_agent_scene_v1 *scene = plutos_agent_provider_v1_get_scene(m_provider, surface);
        m_scenes[w] = new Scene(this, w, scene, ring);
        connect(w, &QObject::destroyed, this, &Bridge::windowDestroyed, Qt::UniqueConnection);
    }
    flushDisplay();
}

void Bridge::windowDestroyed(QObject *object)
{
    // Called as the window goes: compare pointers only, never use it.
    for (auto &[w, s] : m_scenes) {
        if (static_cast<QObject *>(w) == object) {
            drop(w);
            return;
        }
    }
}

void Bridge::observing()
{
    // Qt Quick controls give their items an accessible role and password
    // state only while Qt's accessibility is active, which the platform
    // turns on only for a screen reader. Observed, the app is turned on in
    // process (Qt's AT-SPI service is not started by it) and stays on.
    if (!QAccessible::isActive()) {
        PAP_DEBUG("accessibility turned on");
        QAccessible::setActive(true);
    }
}

void Bridge::drop(QWindow *window)
{
    auto it = m_scenes.find(window);
    if (it == m_scenes.end())
        return;
    if (Scene *s = it->second) {
        s->teardown();
        s->deleteLater();
    }
    m_scenes.erase(it);
    flushDisplay();
}

void Bridge::shutdown()
{
    for (auto &[w, s] : m_scenes) {
        if (s) {
            s->teardown();
            s->deleteLater();
        }
    }
    m_scenes.clear();
    flushDisplay();
    m_down = true;
    // Put back the handler from before ours, unless another came after ours
    // (it chains to ours, which now only passes events on).
    const QAccessible::UpdateHandler current = QAccessible::installUpdateHandler(g_previous);
    if (current != updateHandler)
        QAccessible::installUpdateHandler(current);
    g_bridge = nullptr;
}

} // namespace pap
