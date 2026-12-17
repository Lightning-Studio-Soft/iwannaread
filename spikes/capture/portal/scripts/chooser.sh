#!/bin/sh
# xdg-desktop-portal-wlr "simple" chooser that records every invocation, so a
# run can prove whether the portal asked for a selection or restored one.
# Prints the selection xdpw expects on stdout:
#   "Monitor: <output>"  (default, IWR_CHOOSER_PICK unset or "monitor")
#   "Window: <ext-foreign-toplevel identifier>"  (IWR_CHOOSER_PICK=window:<app_id>)
log=${IWR_CHOOSER_LOG:?IWR_CHOOSER_LOG not set}
pick=${IWR_CHOOSER_PICK:-monitor}
case "$pick" in
window:*)
  app=${pick#window:}
  id=$("$IWR_LSWT" -j | "$IWR_JQ" -r --arg app "$app" '.toplevels[] | select(.["app-id"] == $app) | .identifier' | head -n1)
  sel="Window: $id"
  ;;
*) sel="Monitor: ${IWR_CHOOSER_OUTPUT:-HEADLESS-1}" ;;
esac
echo "$(date +%s.%N) chooser invoked pid=$$ selection=\"$sel\"" >>"$log"
echo "$sel"
