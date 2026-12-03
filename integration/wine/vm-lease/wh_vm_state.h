/* SPDX-License-Identifier: LGPL-2.1-or-later */
/* Wine-side private memory lease state. All operations run under the
 * owning VM manager's lock; this file never dereferences a guest address.
 * Newly authored code for integration with Wine's LGPL memory manager. */
#ifndef WINE_WH_VM_STATE_H
#define WINE_WH_VM_STATE_H
#include <stdint.h>
#include <stddef.h>

#define WH_VM_BYTES 65536u
#define WH_VM_VIEWS 128u
#define WH_VM_HOLDS 256u
enum wh_vm_result { WH_OK, WH_INVALID, WH_UNKNOWN, WH_BUSY, WH_LIMIT };
struct wh_vm_view
{
    const void *identity;
    uintptr_t base;
    uint64_t generation;
    unsigned holds;
};
struct wh_vm_hold
{
    uint64_t id, generation;
    unsigned owner;
};
struct wh_vm_state
{
    uint64_t serial;
    unsigned active_views;
    struct wh_vm_view views[WH_VM_VIEWS];
    struct wh_vm_hold holds[WH_VM_HOLDS];
};

static inline struct wh_vm_view *wh_vm_by_identity(struct wh_vm_state *s, const void *identity)
{
    unsigned i;
    if (!identity || !s->active_views) return NULL;
    for (i = 0; i < WH_VM_VIEWS; ++i)
        if (s->views[i].identity == identity) return &s->views[i];
    return NULL;
}

static inline struct wh_vm_view *wh_vm_overlap(struct wh_vm_state *s, uintptr_t base, size_t size)
{
    unsigned i;
    if (!s->active_views) return NULL;
    if (!size) size = 1;
    for (i = 0; i < WH_VM_VIEWS; ++i)
    {
        struct wh_vm_view *v = &s->views[i];
        if (!v->identity) continue;
        /* Subtraction avoids wraparound even for malformed caller extents. */
        if (base < v->base ? v->base - base < size : base - v->base < WH_VM_BYTES)
            return v;
    }
    return NULL;
}

/* The caller must pass a freshly created authoritative view, not a
 * view discovered after an unrelated allocation has been exposed. */
static inline enum wh_vm_result wh_vm_register(struct wh_vm_state *s, const void *identity, uintptr_t base)
{
    unsigned i;
    if (!identity || !base || base % WH_VM_BYTES || base > UINTPTR_MAX - WH_VM_BYTES)
        return WH_INVALID;
    if (wh_vm_by_identity(s, identity) || wh_vm_overlap(s, base, WH_VM_BYTES))
        return WH_BUSY;
    for (i = 0; i < WH_VM_VIEWS && s->views[i].identity; ++i) {}
    if (i == WH_VM_VIEWS || s->serial == UINT64_MAX) return WH_LIMIT;
    s->views[i] = (struct wh_vm_view){identity, base, ++s->serial, 0};
    ++s->active_views;
    return WH_OK;
}

static inline enum wh_vm_result wh_vm_acquire(struct wh_vm_state *s, const void *identity,
                                               uintptr_t base, uint64_t *id)
{
    struct wh_vm_view *v = wh_vm_by_identity(s, identity);
    unsigned i;
    if (!id) return WH_INVALID;
    if (!v || v->base != base) return WH_UNKNOWN;
    for (i = 0; i < WH_VM_HOLDS && s->holds[i].id; ++i) {}
    if (i == WH_VM_HOLDS || s->serial == UINT64_MAX) return WH_LIMIT;
    s->holds[i] = (struct wh_vm_hold){++s->serial, v->generation, (unsigned)(v - s->views)};
    ++v->holds;
    *id = s->holds[i].id;
    return WH_OK;
}

static inline struct wh_vm_view *wh_vm_resolve(struct wh_vm_state *s, uint64_t id)
{
    unsigned i;
    if (!id) return NULL;
    for (i = 0; i < WH_VM_HOLDS; ++i)
    {
        struct wh_vm_hold *h = &s->holds[i];
        struct wh_vm_view *v;
        if (h->id != id) continue;
        if (h->owner >= WH_VM_VIEWS) return NULL;
        v = &s->views[h->owner];
        if (!v->identity || v->generation != h->generation || !v->holds) return NULL;
        return v;
    }
    return NULL;
}

static inline enum wh_vm_result wh_vm_release(struct wh_vm_state *s, uint64_t id)
{
    unsigned i;
    if (!id) return WH_INVALID;
    for (i = 0; i < WH_VM_HOLDS; ++i)
    {
        struct wh_vm_hold *h = &s->holds[i];
        struct wh_vm_view *v;
        if (h->id != id) continue;
        v = wh_vm_resolve(s, id);
        if (v) --v->holds;
        /* Revoked identities still permit cookie cleanup, never publication. */
        *h = (struct wh_vm_hold){0};
        return WH_OK;
    }
    return WH_UNKNOWN;
}

/* Unregistration is an identity boundary even for an unexpected internal
 * deletion. Old cookies remain releasable but cannot address a new view. */
static inline unsigned wh_vm_revoke(struct wh_vm_state *s, const void *identity)
{
    struct wh_vm_view *v = wh_vm_by_identity(s, identity);
    unsigned active;
    if (!v) return 0;
    active = v->holds;
    *v = (struct wh_vm_view){0};
    --s->active_views;
    return active;
}
#endif
