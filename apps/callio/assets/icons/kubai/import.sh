#!/bin/sh
# Downloads the icons Callio uses from Kubai Icons, each in the color chosen for it.
# Usage: sh assets/icons/kubai/import.sh
set -eu
cd "$(dirname "$0")"

# Callio's name, Kubai's name, color. Icons that stand side by side differ in color.
while read -r name source color; do
    curl -fsS -o "$name.svg" "https://icons.kubai.design/api/icon/$source.svg?color=$color"
done <<'ICONS'
admin shield-user 8B5CF6
alert circle-alert F43F5E
automatic-gain gauge 22C55E
background battery-charging 22C55E
changes scroll F59E0B
copy copy 5393FF
create circle-plus 22C55E
delete trash F43F5E
disc disc EC4899
echo waves 06B6D4
effect-air-horn megaphone F97316
effect-applause thumbs-up F59E0B
effect-coins coins F59E0B
effect-correct circle-check 22C55E
effect-crickets moon 5393FF
effect-drum-roll drum F43F5E
effect-duck bird F59E0B
effect-fanfare trophy F59E0B
effect-fart wind 22C55E
effect-gong disc F97316
effect-laser zap 06B6D4
effect-rimshot laugh EC4899
effect-sad-trombone frown 5393FF
effect-spring rabbit EC4899
effect-suspense ghost 8B5CF6
effect-wrong circle-x F43F5E
effects party-popper EC4899
emoji smile F59E0B
fingerprint shield-check 22C55E
haptics smartphone EC4899
hear headphones 06B6D4
hear-off headphones-off F97316
hello headset 5393FF
invite user-plus EC4899
key key F59E0B
kick user-minus F97316
leave phone-x F43F5E
limiter activity F43F5E
listen music 5393FF
lock lock F97316
log file-text EC4899
members users 06B6D4
mic mic 5393FF
mic-off mic-off F97316
mini-window picture-in-picture 5393FF
more more-horizontal 8B5CF6
name user EC4899
noise sparkles 8B5CF6
owner crown F59E0B
password lock-keyhole 22C55E
picture image 06B6D4
project globe 06B6D4
quality audio-lines EC4899
remove-account user-x F43F5E
room door-open F59E0B
room-settings settings F59E0B
server server 5393FF
settings settings 8B5CF6
sign-out log-out F43F5E
signal signal 22C55E
signal-off wifi-off F43F5E
signal-slow signal F59E0B
soften feather F59E0B
sounds bell F59E0B
speaker speaker 8B5CF6
speaking volume 22C55E
update download 22C55E
version info 5393FF
volume-off volume-off F97316
warning triangle-alert F59E0B
ICONS
