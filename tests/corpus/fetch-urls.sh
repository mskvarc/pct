#!/usr/bin/env bash
# Downloads the real-world URL lists of tests/url_corpus.rs from a pinned commit of ada-url/url-various-datasets and
# checks each against its SHA-256. The lists are about 26 MB, so they stay out of the repository.
set -euo pipefail

commit=96a6fdd1e36a98904025ed5d1efd5ac9375bc18c
base="https://raw.githubusercontent.com/ada-url/url-various-datasets/$commit"
dir="$(cd "$(dirname "$0")" && pwd)/urls"
mkdir -p "$dir"

while read -r sum path name; do
  if [ ! -f "$dir/$name" ] || ! echo "$sum  $dir/$name" | shasum -a 256 -c --status; then
    curl -fsSL -o "$dir/$name" "$base/$path"
  fi
  echo "$sum  $dir/$name" | shasum -a 256 -c
done <<'LISTS'
b11a9be08fc3065413e60b1bcddcb2b50ee0eb4923158d1a1a9e251cf89970d3 top100/top100.txt top100.txt
7b1074fe663a8544784fd5f390fbe18bdff7b4cc3ba45c6081deb2619e3c8544 wikipedia/wikipedia_100k.txt wikipedia_100k.txt
0f797f595c07ba9e7b7ca9df88ee14053791e336883d286239a9cc54285d4963 files/linux_files.txt linux_files.txt
34f72b5869af1a2305e5998a94de36da28d0f17e565e2e53509878d39d0135f2 others/kasztp.txt kasztp.txt
LISTS
