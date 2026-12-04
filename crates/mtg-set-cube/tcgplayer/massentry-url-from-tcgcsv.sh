#!/bin/sh
# Build a TCGplayer Mass Entry link holding every card of one TCGplayer group (set), from the
# public tcgcsv.com mirror of TCGplayer's catalog: the worst-case "everything missing" list for
# probing how long a Mass Entry link may be.
#
#   massentry-url-from-tcgcsv.sh CATEGORY GROUP_ID PRODUCTLINE
#   massentry-url-from-tcgcsv.sh 3 23353 Pokemon      # 3 = Pokémon on tcgcsv
#
# Lines follow pokedumpster's mass_entry_line: "1 <Name> - <Number> [<ABBREV>]", Number from the
# product's extendedData, name with any " - <Number>" suffix TCGplayer already carries removed.
# Products without a Number (sealed, code cards) are left out. Prints the URL on stdout and
# "<lines> lines, <chars> chars [ABBREV]" on stderr. Needs curl and jq.
set -eu
cat_id=$1 group=$2 line=$3
base=https://tcgcsv.com/tcgplayer/$cat_id
abbrev=$(curl -fsS "$base/groups" | jq -r --argjson g "$group" '.results[] | select(.groupId == $g) | .abbreviation')
[ -n "$abbrev" ] && [ "$abbrev" != null ] || { echo "group $group has no abbreviation" >&2; exit 1; }
url=$(curl -fsS "$base/$group/products" | jq -r --arg ab "$abbrev" --arg pl "$line" '
  [ .results[]
    | (.extendedData // [] | map(select(.name == "Number")) | .[0].value) as $num
    | select($num != null)
    | (.name | sub(" - [^ ]+$"; "")) as $n
    | "1 \($n) - \($num) [\($ab)]" ]
  | "https://www.tcgplayer.com/massentry?productline=\($pl)&c=" + (map(@uri) | join("%7C%7C"))')
echo "$url"
lines=$(printf '%s' "$url" | grep -o '%7C%7C' | wc -l | awk '{print $1 + 1}')
echo "$lines lines, $(printf '%s' "$url" | wc -c | tr -d ' ') chars [$abbrev]" >&2
