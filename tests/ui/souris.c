/* Souris virtuelle pour les essais. Une commande par ligne :
 *   X Y        déplace le pointeur
 *   +N  -N     appuie, relâche (N : 1 gauche, 2 milieu, 3 droit)
 *   ~N         tourne la molette de N crans (négatif : vers le haut)
 * Elle reste branchée tant que son entrée est ouverte : une souris qui disparaît ferait perdre le survol. */
#include <linux/input-event-codes.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <wayland-client.h>

#include "wlr-virtual-pointer-unstable-v1-client-protocol.h"

static struct zwlr_virtual_pointer_manager_v1 *manager;

static void global(void *data, struct wl_registry *registry, uint32_t name, const char *interface, uint32_t version)
{
	(void)data, (void)version;
	if (strcmp(interface, zwlr_virtual_pointer_manager_v1_interface.name) == 0)
		manager = wl_registry_bind(registry, name, &zwlr_virtual_pointer_manager_v1_interface, 1);
}

static void global_remove(void *data, struct wl_registry *registry, uint32_t name)
{
	(void)data, (void)registry, (void)name;
}

static const struct wl_registry_listener listener = {.global = global, .global_remove = global_remove};

int main(int argc, char **argv)
{
	if (argc != 3) {
		fprintf(stderr, "usage : souris LARGEUR HAUTEUR\n");
		return 2;
	}
	uint32_t width = strtoul(argv[1], NULL, 10), height = strtoul(argv[2], NULL, 10);
	struct wl_display *display = wl_display_connect(NULL);
	if (!display)
		return 1;
	wl_registry_add_listener(wl_display_get_registry(display), &listener, NULL);
	wl_display_roundtrip(display);
	if (!manager)
		return 1;
	struct zwlr_virtual_pointer_v1 *pointer =
		zwlr_virtual_pointer_manager_v1_create_virtual_pointer(manager, NULL);
	wl_display_roundtrip(display);
	printf("prête\n");
	fflush(stdout);

	static const uint32_t buttons[] = {BTN_LEFT, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT};
	char line[64];
	while (fgets(line, sizeof line, stdin)) {
		unsigned x, y;
		/* L'heure vraie : Qt y mesure le double clic. */
		struct timespec now;
		clock_gettime(CLOCK_MONOTONIC, &now);
		uint32_t time = now.tv_sec * 1000 + now.tv_nsec / 1000000;
		if (line[0] == '+' || line[0] == '-') {
			zwlr_virtual_pointer_v1_button(pointer, time, buttons[(line[1] - '0') & 3],
						       line[0] == '+' ? WL_POINTER_BUTTON_STATE_PRESSED
								      : WL_POINTER_BUTTON_STATE_RELEASED);
		} else if (line[0] == '~') {
			int steps = atoi(line + 1);
			zwlr_virtual_pointer_v1_axis_source(pointer, WL_POINTER_AXIS_SOURCE_WHEEL);
			zwlr_virtual_pointer_v1_axis_discrete(pointer, time, WL_POINTER_AXIS_VERTICAL_SCROLL,
							      wl_fixed_from_int(steps * 15), steps);
		} else if (sscanf(line, "%u %u", &x, &y) == 2) {
			zwlr_virtual_pointer_v1_motion_absolute(pointer, time, x, y, width, height);
		} else {
			continue;
		}
		zwlr_virtual_pointer_v1_frame(pointer);
		wl_display_roundtrip(display);
		printf("fait\n");
		fflush(stdout);
	}
	return 0;
}
