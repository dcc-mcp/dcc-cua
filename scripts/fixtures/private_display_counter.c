// Standalone GTK test target. Only a left-button press and subsequent
// release inside this window can advance the counter. No automation API.
#include <gtk/gtk.h>
#include <stdio.h>

static GtkWidget *counter, *progress;
static unsigned int clicks;
static gboolean pressed;
static FILE *readback;

static gboolean handle_button(GtkWidget *widget, GdkEventButton *event, gpointer data) {
    (void)data;
    if (event->button != 1)
        return FALSE;
    if (event->type == GDK_BUTTON_PRESS) {
        pressed = TRUE;
        return TRUE;
    }
    if (!pressed || event->type != GDK_BUTTON_RELEASE)
        return FALSE;
    pressed = FALSE;
    if (event->x < 0 || event->y < 0 ||
        event->x >= gtk_widget_get_allocated_width(widget) ||
        event->y >= gtk_widget_get_allocated_height(widget))
        return FALSE;
    ++clicks;
    gchar *text = g_strdup_printf("<span size='88000' weight='bold'>%02u</span>", clicks);
    gtk_label_set_markup(GTK_LABEL(counter), text);
    g_free(text);
    gtk_progress_bar_set_fraction(GTK_PROGRESS_BAR(progress), MIN(clicks, 4) / 4.0);
    if (readback) {
        fprintf(readback, "%u\n", clicks);
        fflush(readback);
    }
    return TRUE;
}

int main(int argc, char **argv) {
    gtk_init(&argc, &argv);
    if (argc == 2) {
        readback = fopen(argv[1], "wx");
        if (!readback)
            return 1;
    }
    GtkWidget *window = gtk_window_new(GTK_WINDOW_TOPLEVEL);
    gtk_window_set_title(GTK_WINDOW(window), "Private display counter");
    gtk_window_set_default_size(GTK_WINDOW(window), 960, 600);
    gtk_window_set_resizable(GTK_WINDOW(window), FALSE);
    GtkWidget *box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 28);
    gtk_container_set_border_width(GTK_CONTAINER(box), 64);
    GtkWidget *title = gtk_label_new(NULL);
    gtk_label_set_markup(GTK_LABEL(title), "<span size='26000'>Private X11 desktop</span>");
    counter = gtk_label_new(NULL);
    gtk_label_set_markup(GTK_LABEL(counter), "<span size='88000' weight='bold'>00</span>");
    progress = gtk_progress_bar_new();
    gtk_box_pack_start(GTK_BOX(box), title, FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(box), counter, TRUE, TRUE, 0);
    gtk_box_pack_start(GTK_BOX(box), gtk_label_new("Completed left clicks"), FALSE, FALSE, 0);
    gtk_box_pack_start(GTK_BOX(box), progress, FALSE, FALSE, 0);
    gtk_container_add(GTK_CONTAINER(window), box);
    gtk_widget_add_events(window, GDK_BUTTON_PRESS_MASK | GDK_BUTTON_RELEASE_MASK);
    g_signal_connect(window, "button-press-event", G_CALLBACK(handle_button), NULL);
    g_signal_connect(window, "button-release-event", G_CALLBACK(handle_button), NULL);
    g_signal_connect(window, "destroy", G_CALLBACK(gtk_main_quit), NULL);
    gtk_widget_show_all(window);
    gtk_main();
    return 0;
}
