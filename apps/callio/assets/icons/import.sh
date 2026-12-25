#!/bin/sh
# Downloads the icons Callio uses from Kubai Icons, each in the color chosen for it.
# Usage: sh assets/icons/import.sh
set -eu
cd "$(dirname "$0")"

# Callio's name, Kubai's name, color. Icons that stand side by side differ in color.
while read -r name source color; do
    curl -fsS -o "$name.svg" "https://icons.kubai.design/api/icon/$source.svg?color=$color"
done <<'ICONS'
alert circle-alert F43F5E
chevron-down chevron-down 64748B
fingerprint shield-check 22C55E
leave phone-x F43F5E
loading sync 06B6D4
mic mic 5393FF
mic-off mic-off F97316
name user EC4899
room door-open F59E0B
server server 5393FF
speaker speaker 8B5CF6
speaking volume 22C55E
warning triangle-alert F59E0B
ICONS
