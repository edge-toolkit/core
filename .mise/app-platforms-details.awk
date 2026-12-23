# Gives the Windows runner's resource file the app's `name` and `copyright` in the executable's version details.
/VALUE "(FileDescription|ProductName)"/ { sub(/, ".*" "/, ", \"" name "\" \"") }
/VALUE "LegalCopyright"/ { sub(/, ".*" "/, ", \"" copyright "\" \"") }
{ print }
