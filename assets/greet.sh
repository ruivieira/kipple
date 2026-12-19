#!/usr/bin/env bash
# @description Greet someone, with language-specific punctuation
# @param name - Who to greet
# @--greeting = Hello - Greeting word (English only)
# @--lang ? en | fr | es - Language
greeting=Hello
lang=en
while [ $# -gt 0 ]; do
  case "$1" in
    --greeting) greeting=$2; shift 2 ;;
    --lang) lang=$2; shift 2 ;;
    *) name=$1; shift ;;
  esac
done
case "$lang" in
  fr) echo "Salut, ${name:-there} !" ;;
  es) echo "¡Hola, ${name:-there}!" ;;
  *) echo "$greeting, ${name:-there}!" ;;
esac
