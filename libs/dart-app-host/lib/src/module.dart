/// What a module compiled into the app provides.
library;

import 'package:flutter/widgets.dart';

import 'host.dart';

/// One module of the app: a screen of its own, built on what the [AppHost] lends it.
abstract interface class AppModule {
  /// A stable identifier, unique among the app's modules.
  String get id;

  /// The name the app's module list shows.
  String get title;

  /// One sentence the module list shows under the title.
  String get description;

  /// The icon the module list shows.
  IconData get icon;

  /// The module's screen, using [host] for every piece of hardware or system access.
  ///
  /// The screen is built when the module is opened and disposed when it is left, so it owns whatever it starts.
  Widget build(BuildContext context, AppHost host);
}
