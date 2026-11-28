/* Arm queue, claims and the overflow state of one page for the Linux edit bindings. Only GLib, so the probe in
 * edit_arms_probe.c runs the same code without WebKit. Contract: docs/design/systems/webview.md, editing
 * actions section.
 *
 * - The UI arms a bound key, then lets that key enter WebKit's input queue. An arm always arrives before its
 *   key, and keys arrive in input order.
 * - At most EDIT_ARMS_MAX arms wait. One more arm overflows: every waiting arm is dropped and the page closes.
 *   While closed every arm is refused and every claimed key is cancelled without a command, so no key whose
 *   arm was dropped can take a later arm.
 * - A refused arm's reply carries the number of this closure. Once the UI has stopped sending bound keys it
 *   puts that closure's reopen key (edit_arms_reopen_code) into WebKit's input queue. Keys reach the
 *   listener in input order, so when that key arrives every key sent before it has passed, and the page
 *   accepts arms again. A reopen key of an earlier closure that is still queued does not reopen a later one.
 *   Reopen keys are always cancelled. If the key never reaches the listener the page stays closed (a
 *   document load does not reset it). */
#ifndef TASTY_EDIT_ARMS_H
#define TASTY_EDIT_ARMS_H

#include <glib.h>

#define EDIT_ARMS_MAX 64
/* Reopen keys: a private use code point U+E000 + (closure % EDIT_ARMS_REOPEN_SPAN) with Ctrl, Shift, Alt and
 * Meta. A key with no keyCode is keyed by its keyIdentifier code point with IDENTIFIER_KEY set, as
 * selection.rs keys it. selection.rs sends the same keys. */
#define EDIT_ARMS_IDENTIFIER_KEY 0x800000u
#define EDIT_ARMS_REOPEN_BASE 0xE000u
#define EDIT_ARMS_REOPEN_SPAN 0x1000u
#define EDIT_ARMS_REOPEN_MODS 15u

typedef struct {
    guint64 nonce;
    guint key_code;
    guint mods;
    /* Copy and Cut act only on a range selection. Without one the key is not Tasty's: it goes on to
     * the engine default and the page handlers like any unbound key. */
    gboolean needs_range;
} Arm;

typedef struct {
    GQueue arms;
    /* (key_code << 8 | mods) of claimed combinations. */
    GHashTable *claims;
    /* Overflowed and this closure's reopen key has not arrived yet. */
    gboolean closed;
    /* Overflows so far; the current or last closure. */
    guint closures;
} EditArms;

typedef enum {
    /* Not a claimed combination: the key is not Tasty's. */
    EDIT_KEY_NOT_CLAIMED,
    /* The key took an arm. */
    EDIT_KEY_TAKEN,
    /* A claimed key with no live arm: cancelled without a command. */
    EDIT_KEY_CANCELLED,
    /* The reopen key of a closed page: cancelled, and the page accepts arms again. */
    EDIT_KEY_REOPENED,
} EditKey;

static inline void
edit_arms_init(EditArms *arms)
{
    g_queue_init(&arms->arms);
    arms->claims = g_hash_table_new(g_direct_hash, g_direct_equal);
    arms->closed = FALSE;
    arms->closures = 0;
}

static inline void
edit_arms_clear(EditArms *arms)
{
    g_queue_clear_full(&arms->arms, g_free);
    g_hash_table_destroy(arms->claims);
}

static inline guint
edit_arms_reopen_code(guint closure)
{
    return EDIT_ARMS_IDENTIFIER_KEY | (EDIT_ARMS_REOPEN_BASE + closure % EDIT_ARMS_REOPEN_SPAN);
}

static inline gpointer
edit_arms_combo(guint key_code, guint mods)
{
    return GUINT_TO_POINTER((key_code << 8) | mods);
}

/* Claims the combination first, so a refused key is cancelled rather than reaching the engine's empty
 * copy. Returns whether the arm waits for its key. */
static inline gboolean
edit_arms_arm(EditArms *arms, const Arm *arm)
{
    g_hash_table_add(arms->claims, edit_arms_combo(arm->key_code, arm->mods));
    if (!arms->closed && g_queue_get_length(&arms->arms) >= EDIT_ARMS_MAX) {
        arms->closed = TRUE;
        arms->closures++;
        g_queue_clear_full(&arms->arms, g_free);
    }
    if (arms->closed)
        return FALSE;
    g_queue_push_tail(&arms->arms, g_memdup2(arm, sizeof *arm));
    return TRUE;
}

static inline void
edit_arms_unclaim(EditArms *arms, guint key_code, guint mods)
{
    g_hash_table_remove(arms->claims, edit_arms_combo(key_code, mods));
}

/* Matches a keydown. The reopen key is never Tasty's edit key: it is cancelled, and reopens a closed
 * page. Otherwise takes the oldest arm for this key: arms are answered in input order, an arm the UI
 * has since invalidated still consumes its own key (the UI drops that reply), and arms ahead of the match
 * belong to keys a page stopped before the listener and are dropped. On EDIT_KEY_TAKEN `*taken` is the
 * arm, owned by the caller. */
static inline EditKey
edit_arms_key(EditArms *arms, guint key_code, guint mods, Arm **taken)
{
    *taken = NULL;
    guint code_point = key_code & ~EDIT_ARMS_IDENTIFIER_KEY;
    if ((key_code & EDIT_ARMS_IDENTIFIER_KEY) && mods == EDIT_ARMS_REOPEN_MODS
        && code_point >= EDIT_ARMS_REOPEN_BASE && code_point < EDIT_ARMS_REOPEN_BASE + EDIT_ARMS_REOPEN_SPAN) {
        if (!arms->closed || key_code != edit_arms_reopen_code(arms->closures))
            return EDIT_KEY_CANCELLED;
        arms->closed = FALSE;
        return EDIT_KEY_REOPENED;
    }
    if (!g_hash_table_contains(arms->claims, edit_arms_combo(key_code, mods)))
        return EDIT_KEY_NOT_CLAIMED;
    if (arms->closed)
        return EDIT_KEY_CANCELLED;
    for (GList *l = arms->arms.head; l; l = l->next) {
        Arm *arm = l->data;
        if (arm->key_code == key_code && arm->mods == mods) {
            Arm *ahead;
            while ((ahead = g_queue_peek_head(&arms->arms)) != arm)
                g_free(g_queue_pop_head(&arms->arms));
            *taken = g_queue_pop_head(&arms->arms);
            return EDIT_KEY_TAKEN;
        }
    }
    return EDIT_KEY_CANCELLED;
}

/* Whether the listener cancels this keydown: its default action and its later propagation. A claimed
 * edit key that Tasty runs belongs to Tasty: the engine default does not run, and page handlers after the
 * document capture phase do not see it, so they cannot change the selection before the command runs. A
 * claimed key with no live arm and every reopen key are cancelled without a command. A Copy or Cut with
 * nothing selected (`range` false) does not act, so it goes on to the engine and the page. */
static inline gboolean
edit_arms_cancels(EditKey matched, const Arm *taken, gboolean range)
{
    if (matched == EDIT_KEY_NOT_CLAIMED)
        return FALSE;
    return !taken || range || !taken->needs_range;
}

#endif
