// SPDX-License-Identifier: LGPL-2.1-or-later
// sdl-oracle — SDL 3's own answers for the phase 3 gate (lab guest only; InputCaps never links SDL).
//   sdl-oracle [--db FILE] [GUID...]
// Lists the joysticks SDL sees through evdev (HIDAPI off, so the GUIDs are the evdev ones InputCaps
// computes), then the mapping SDL returns for each joystick's GUID and for each GUID given. With
// --db, the file's mappings are added first (SDL_AddGamepadMappingsFromFile), on top of SDL's
// built-in database. Output, one line each:
//   joystick <path> <guid> <name>
//   mapping <guid> <mapping string, or "-" when SDL has none>
#include <SDL3/SDL.h>
#include <stdio.h>
#include <string.h>

static void print_mapping(SDL_GUID g) {
    char s[33];
    SDL_GUIDToString(g, s, sizeof s);
    char *m = SDL_GetGamepadMappingForGUID(g);
    printf("mapping %s %s\n", s, m ? m : "-");
    SDL_free(m);
}

int main(int argc, char **argv) {
    SDL_SetHint(SDL_HINT_JOYSTICK_HIDAPI, "0");
    if (!SDL_Init(SDL_INIT_JOYSTICK | SDL_INIT_GAMEPAD)) {
        fprintf(stderr, "sdl-oracle: %s\n", SDL_GetError());
        return 1;
    }
    int first = 1;
    if (argc > 2 && strcmp(argv[1], "--db") == 0) {
        if (SDL_AddGamepadMappingsFromFile(argv[2]) < 0) {
            fprintf(stderr, "sdl-oracle: %s\n", SDL_GetError());
            return 1;
        }
        first = 3;
    }
    int n = 0;
    SDL_JoystickID *ids = SDL_GetJoysticks(&n);
    for (int i = 0; i < n; i++) {
        char s[33];
        SDL_GUIDToString(SDL_GetJoystickGUIDForID(ids[i]), s, sizeof s);
        const char *path = SDL_GetJoystickPathForID(ids[i]);
        const char *name = SDL_GetJoystickNameForID(ids[i]);
        printf("joystick %s %s %s\n", path ? path : "-", s, name ? name : "");
    }
    for (int i = 0; i < n; i++) {
        print_mapping(SDL_GetJoystickGUIDForID(ids[i]));
    }
    for (int i = first; i < argc; i++) {
        print_mapping(SDL_StringToGUID(argv[i]));
    }
    SDL_free(ids);
    SDL_Quit();
    return 0;
}
