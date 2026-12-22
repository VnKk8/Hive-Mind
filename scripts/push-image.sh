#!/usr/bin/env bash
# Pushes one image. The registry sometimes breaks off in the middle ("unknown blob"), so it gets three tries.
# Layers that have arrived are not sent again.
for pause in 10 30 ""; do
  docker push "$1" && exit
  [ -z "$pause" ] || { echo "The upload broke off. Trying again in $pause seconds."; sleep "$pause"; }
done
echo "::error::$1 could not be pushed in three tries. Start the release again: Actions -> Release -> Run workflow."
exit 1
