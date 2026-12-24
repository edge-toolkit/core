# Rewrites the Linux runner flutter create writes, my_application.cc, for the app.
# The window takes the macOS app's name, given as -v name=..., and the Flutter view is laid out as webview_plus embeds
# its WebKitGTK views. webview_plus puts each WebView under the view, in a GtkOverlay, and the view, drawn with a
# transparent background, leaves a hole where the WebView shows. The view must be an overlay child rather than the
# overlay's main child, which is an empty GtkFixed, or the plugin falls back to a texture mode that does not render,
# and the layout must exist before the view is realized: moving a realized view into a new container breaks the
# engine's GL context, which blanks the whole window. Each rewrite matches only the line as flutter create writes it,
# so running this over a runner it has already rewritten changes nothing.
/gtk_window_set_title[(]window, / {
  sub(/"[^"]*"/, "\"" name "\"")
}
/gdk_rgba_parse[(]&background_color, "#000000"[)];/ {
  sub(/"#000000"/, "\"#00000000\"")
}
/^  gtk_container_add[(]GTK_CONTAINER[(]window[)], GTK_WIDGET[(]view[)][)];$/ {
  print "  GtkWidget* overlay = gtk_overlay_new();"
  print "  GtkWidget* backdrop = gtk_fixed_new();"
  print "  gtk_container_add(GTK_CONTAINER(overlay), backdrop);"
  print "  gtk_widget_show(backdrop);"
  print "  gtk_overlay_add_overlay(GTK_OVERLAY(overlay), GTK_WIDGET(view));"
  print "  gtk_widget_show(overlay);"
  print "  gtk_container_add(GTK_CONTAINER(window), overlay);"
  next
}
{ print }
