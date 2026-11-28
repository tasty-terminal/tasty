/* Runs the edit arm state of edit_arms.h without WebKit, for the unit tests in selection.rs.
 * Reads one command per line on stdin and prints one line per arm or key:
 *   arm <nonce> <key code> <mods> [range]
 *       ->  "arm <nonce> accepted" | "arm <nonce> refused <closure>". `range` arms a Copy or Cut, which acts
 *           only on a range selection; the probe's keys never have one.
 *   key <key code> <mods>
 *       ->  "key taken <nonce> <keydown>" | "key cancelled <keydown>" | "key reopened <keydown>" |
 *           "key unclaimed <keydown>", where <keydown> is "blocked" when the listener cancels the keydown's
 *           default action and later propagation, "passes" otherwise
 *   reopen <closure>                ->  the reopen key of that closure, printed like "key"
 *   unclaim <key code> <mods>       ->  no output
 *   code <closure>                  ->  "code <closure> <key code>", the key code of that closure's reopen key */
#include <stdio.h>
#include <string.h>

#include "edit_arms.h"

int
main(void)
{
    EditArms arms;
    edit_arms_init(&arms);
    char line[256];
    while (fgets(line, sizeof line, stdin)) {
        unsigned long long nonce = 0;
        unsigned int code = 0, mods = 0;
        char range[8] = "";
        int fields = sscanf(line, "arm %llu %u %u %7s", &nonce, &code, &mods, range);
        if (fields >= 3) {
            Arm arm = { .nonce = nonce, .key_code = code, .mods = mods, .needs_range = strcmp(range, "range") == 0 };
            if (edit_arms_arm(&arms, &arm))
                printf("arm %llu accepted\n", nonce);
            else
                printf("arm %llu refused %u\n", nonce, arms.closures);
        } else if (sscanf(line, "key %u %u", &code, &mods) == 2
                   || (sscanf(line, "reopen %u", &code) == 1
                       && (code = edit_arms_reopen_code(code), mods = EDIT_ARMS_REOPEN_MODS, TRUE))) {
            Arm *taken = NULL;
            EditKey matched = edit_arms_key(&arms, code, mods, &taken);
            const char *keydown = edit_arms_cancels(matched, taken, FALSE) ? "blocked" : "passes";
            switch (matched) {
            case EDIT_KEY_NOT_CLAIMED:
                printf("key unclaimed %s\n", keydown);
                break;
            case EDIT_KEY_TAKEN:
                printf("key taken %llu %s\n", (unsigned long long)taken->nonce, keydown);
                break;
            case EDIT_KEY_CANCELLED:
                printf("key cancelled %s\n", keydown);
                break;
            case EDIT_KEY_REOPENED:
                printf("key reopened %s\n", keydown);
                break;
            }
            g_free(taken);
        } else if (sscanf(line, "code %u", &code) == 1) {
            printf("code %u %u\n", code, edit_arms_reopen_code(code));
        } else if (sscanf(line, "unclaim %u %u", &code, &mods) == 2) {
            edit_arms_unclaim(&arms, code, mods);
        } else if (strspn(line, " \t\r\n") != strlen(line)) {
            fprintf(stderr, "edit_arms_probe: bad line: %s", line);
            return 2;
        }
    }
    edit_arms_clear(&arms);
    return 0;
}
