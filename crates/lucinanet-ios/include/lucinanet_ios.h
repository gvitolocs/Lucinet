/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file. You can obtain one at https://mozilla.org/MPL/2.0/. */

/* LucinaNet's iOS core, as the Swift side of ios/LucinaNet sees it.
 *
 * Built for a device: cargo build --release --target aarch64-apple-ios -p lucinanet-ios
 * gives target/aarch64-apple-ios/release/liblucinanet_ios.a, which is liblucinanet_ios.a below.
 * The simulator needs aarch64-apple-ios-sim built the same way into its own directory.
 *
 * Three rules every caller keeps:
 *   ONE THREAD. There is no lock. Call all of this from the main thread, which is where SwiftUI
 *           and WKWebView's delegate callbacks already are.
 *   OWNERSHIP. A char * returned by a call below is yours: copy what you need out of it and pass
 *           the pointer itself to lucinanet_ios_string_free. A state returned by
 *           lucinanet_ios_init is yours: give it to lucinanet_ios_free when the app is done with it.
 *   NULL IS ALLOWED EVERYWHERE and means "no answer": a null state or a null string in gives null,
 *           false or nothing done, never a crash.
 */

#ifndef LUCINANET_IOS_H
#define LUCINANET_IOS_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* The app's whole Rust side: the history store, the bookmark file, the address bar's engine and the
 * tunnel's state. Opaque on purpose - the Swift side never reads a field, it asks questions. */
typedef struct LucinaIosState LucinaIosState;

/* Open the profile in data_dir_utf8, making the directory if it is not there, and read its
 * history.json and bookmarks.json. A file that cannot be read starts that store empty. NULL if the
 * path is null, is not UTF-8, or could not be prepared. */
LucinaIosState *lucinanet_ios_init(const char *data_dir_utf8);

/* Release a state and everything it holds. NULL does nothing. */
void lucinanet_ios_free(LucinaIosState *state);

/* Turn Incognito on or off. While it is on, nothing is recorded, nothing is listed and nothing is
 * cleared: the record on disk belongs to the normal session, and a private window neither reads it
 * nor destroys it. */
void lucinanet_ios_set_incognito(LucinaIosState *state, bool on);

/* Whether the window is private. false for a NULL state. */
bool lucinanet_ios_is_incognito(const LucinaIosState *state);

/* A page the person was shown, and its title (NULL while the page has none yet). Nothing happens
 * while Incognito is on, and nothing for an address the store refuses: about:, data:, a credential
 * in the authority, an address over 2000 characters. */
void lucinanet_ios_record_visit(LucinaIosState *state, const char *url, const char *title);

/* The record as a UTF-8 JSON array, newest visit first, at most limit of them:
 *       [{"url":"https://example.com/","title":"Example","label":"Example"}, ...]
 * title is a string or null; label is what a row shows - the title when the page had one, the address when it
 * did not. An empty array while Incognito is on, and for limit 0. NULL for a NULL
 * state. Free the result with lucinanet_ios_string_free. */
char *lucinanet_ios_list_history_json(const LucinaIosState *state, size_t limit);

/* Everything visited, gone, file included. Does nothing while Incognito is on. */
void lucinanet_ios_clear_history(LucinaIosState *state);

/* What Enter does with the text in the address bar, answered as the address to load: "example.com"
 * gains a scheme, "rust bindings" becomes a search, "w lucina" uses the keyword of the bookmark
 * that carries it. NULL when the bar would not act - blank text, javascript:, a search with no
 * usable engine - and the field then says so instead of loading something. Free the result with
 * lucinanet_ios_string_free. */
char *lucinanet_ios_resolve_input(const LucinaIosState *state, const char *input);

/* The residential tunnel as one JSON object, for the pill above the bar:
 *       {"state":"off","proxy":null,"exit_ip":null,"country":null,"detail":null,"label":"VPN off"}
 * state is "off", "connecting", "connected" or "error"; detail carries the words an error earned; label is
 * the pill's own words, so the shell shows them without making them.
 * A phone has no ssh to spawn, so the tunnel this build holds is never raised and reads "off".
 * Free the result with lucinanet_ios_string_free. */
char *lucinanet_ios_vpn_status_json(const LucinaIosState *state);

/* What scrolling the page does to the bottom bar: 1 hides it, -1 brings it back, 0 leaves it alone.
 * y is where the page is and last where it was, both measured from the top of the visible area; by_hand
 * is false for a scroll the page or a layout did on its own, which never moves the bar, and at_end says
 * the person has reached the last screenful. It reads the scroll alone, so it takes no state. */
int8_t lucinanet_ios_bar_action(double y, double last, bool by_hand, bool at_end);

/* The words a load that did not arrive is worth showing, or NULL when nothing is to be said: a
 * navigation replaced by another (a redirect, a download, a second tap) is not a failure, and neither is
 * a reason with no words in it. code is the engine's error code and detail what the engine said. Free
 * the result with lucinanet_ios_string_free. */
char *lucinanet_ios_load_error_text(int32_t code, const char *detail);

/* Release a char * one of the calls above returned. NULL does nothing. */
void lucinanet_ios_string_free(char *s);

#ifdef __cplusplus
}
#endif

#endif /* LUCINANET_IOS_H */
