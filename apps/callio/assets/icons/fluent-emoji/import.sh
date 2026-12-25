#!/bin/sh
# Downloads the emoji that people send each other from Fluent Emoji, through Iconify.
# Usage: sh assets/icons/fluent-emoji/import.sh
set -eu
cd "$(dirname "$0")"

curl -fsS -o LICENSE https://raw.githubusercontent.com/microsoft/fluentui-emoji/main/LICENSE
# Callio's name, Fluent Emoji's name.
while read -r name source; do
    curl -fsS -o "$name.svg" "https://api.iconify.design/fluent-emoji/$source.svg"
done <<'EMOJI'
angry pouting-face
clap clapping-hands
cool smiling-face-with-sunglasses
cry loudly-crying-face
eyes eyes
heart red-heart
joy face-with-tears-of-joy
love smiling-face-with-heart-eyes
party party-popper
plead pleading-face
poo pile-of-poo
sleep sleeping-face
think thinking-face
thumbs-up thumbs-up
wave waving-hand
wow face-with-open-mouth
EMOJI
