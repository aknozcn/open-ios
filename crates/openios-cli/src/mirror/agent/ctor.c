/* Runs when the app's image is loaded, before main: starts the OpenIOS mirror
   agent's registration (MirrorAgent.swift). Added only by `--mirror`. */
extern void openios_mirror_register(void);

__attribute__((constructor)) static void openios_mirror_constructor(void) {
    openios_mirror_register();
}
