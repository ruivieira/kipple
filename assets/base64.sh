#!/usr/bin/env bash
# @description Encode text as base64
# @param text - Text to encode
# @--wrap - Wrap the output at 76 columns
text=$1
if [ "$2" = "--wrap" ]; then
  printf '%s' "$text" | base64
else
  printf '%s' "$text" | base64 | tr -d '\n'
fi
