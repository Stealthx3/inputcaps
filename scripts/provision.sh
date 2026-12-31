#!/usr/bin/env bash
# SPDX-License-Identifier: LGPL-2.1-or-later
# Adapted from AudioCaps main (commit 6f0fa63) scripts/provision.sh, as DisplayCaps adapted it:
# input build deps, the kernel modules for simulated devices, and their reference tools.
# provision.sh — idempotent setup of the build guest (lab-inputcaps-main). Runs inside the guest only.
# Usage: scripts/lab.sh run 'bash scripts/provision.sh'
set -euo pipefail
export DEBIAN_FRONTEND=noninteractive
sudo apt-get update -qq
sudo apt-get install -y -qq build-essential pkg-config git curl strace jq python3 \
  libudev-dev >/dev/null
# Reference tools the gates compare against: evtest, libinput, ir-keytable and cec-ctl (v4l-utils),
# lircd, and SDL 3 for the phase 3 mapping oracle (scripts/sim/sdl-oracle.c).
sudo apt-get install -y -qq evtest libinput-tools v4l-utils ir-keytable lirc libsdl3-dev >/dev/null
# Phase 6: the consumer examples gate (.NET via Mono, valgrind for the C ABI); binutils and podman
# for the portable build (scripts/build-portable.sh), as in DisplayCaps.
sudo apt-get install -y -qq mono-mcs mono-runtime valgrind binutils podman >/dev/null
# usb-pad.sh: offers a simulated USB pad to the Windows guest.
sudo apt-get install -y -qq usbredirect usbutils >/dev/null
# The base image boots Debian's cloud kernel, which has uhid and uinput but not rc-loopback or
# vivid. The generic kernel has all four; boot it (one reboot, then run this script again).
if [[ "$(uname -r)" == *-cloud-* ]]; then
  sudo apt-get install -y -qq linux-image-amd64 >/dev/null
  # apt won't remove the running kernel, so boot the generic one first: grub lists the cloud
  # kernel first when both have the same version.
  gen="$(ls /boot/vmlinuz-*-amd64 | grep -v cloud | sort -V | tail -1)"; gen="${gen#/boot/vmlinuz-}"
  sudo sed -i 's/^GRUB_DEFAULT=.*/GRUB_DEFAULT=saved/' /etc/default/grub
  sudo update-grub >/dev/null 2>&1
  sudo grub-set-default "Advanced options for Debian GNU/Linux>Debian GNU/Linux, with Linux $gen"
  echo "provision: generic kernel $gen set as default; reboot the guest and run provision.sh again"
  exit 0
fi
# Running the generic kernel: drop the cloud kernel so a later upgrade can't bring it back first.
if dpkg -l 'linux-image-*-cloud-amd64' 2>/dev/null | grep -q '^ii'; then
  sudo apt-get purge -y -qq linux-image-cloud-amd64 'linux-image-*-cloud-amd64' >/dev/null 2>&1 || true
  sudo update-grub >/dev/null 2>&1 || true
fi
# The lab user reads event nodes like a user in an active seat (uaccess) would: through the input group.
sudo usermod -aG input,video "$USER"   # video: /dev/cec* for the CEC opt-in (phase 4)
# Keep the thin disk thin.
sudo systemctl enable --now fstrim.timer >/dev/null 2>&1 || true
if ! command -v rustup >/dev/null && [ ! -x "$HOME/.cargo/bin/rustup" ]; then
  curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain none
fi
. "$HOME/.cargo/env"
# rust-toolchain.toml in the repo pins the version and components; this installs it.
rustup show active-toolchain >/dev/null 2>&1 || rustup toolchain install stable --profile minimal -c rustfmt,clippy
command -v cargo-deny >/dev/null || cargo install --locked cargo-deny --quiet
# Fuzzing: fuzz/rust-toolchain.toml pins a nightly; cargo-fuzz drives libFuzzer.
(cd fuzz 2>/dev/null && rustup show active-toolchain >/dev/null 2>&1) || true
# Miri, on the same nightly: checks the unsafe GameInput calls against a made-up runtime (docs/LAB.md).
NIGHTLY=$(sed -n 's/^channel = "\(.*\)"/\1/p' fuzz/rust-toolchain.toml 2>/dev/null || true)
if [ -n "$NIGHTLY" ]; then rustup component add --toolchain "$NIGHTLY" miri rust-src; fi
command -v cargo-fuzz >/dev/null || cargo install --locked cargo-fuzz --quiet
grep -q 'cargo/env' "$HOME/.bashrc" || echo '. "$HOME/.cargo/env"' >> "$HOME/.bashrc"
for m in uhid uinput rc-loopback vivid; do
  if sudo modprobe "$m" 2>/dev/null; then echo "module $m: ok"; else echo "module $m: MISSING"; fi
done
rustc --version; cargo deny --version
