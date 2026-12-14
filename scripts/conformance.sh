#!/bin/sh
# Fetch the official FLAC decoder testbench and run the conformance tests.
# The corpus is ~440 MB and CC0-licensed; it is not vendored in this repo.
set -e
DIR="${FLAC_TEST_FILES:-flac-test-files}"
if [ ! -d "$DIR/subset" ]; then
  echo "Fetching the official FLAC test files into $DIR ..."
  git clone --depth 1 https://github.com/ietf-wg-cellar/flac-test-files.git "$DIR"
fi
FLAC_TEST_FILES="$DIR" cargo test -p kryx-flac --release --test conformance -- --nocapture
