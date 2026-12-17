#!/bin/bash
# usage: vram.sh <out-file>; samples whole-GPU memory.used until killed
while true; do nvidia-smi --query-gpu=memory.used --format=csv,noheader,nounits >> "$1"; sleep 0.2; done
