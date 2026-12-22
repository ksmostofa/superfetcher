#!/bin/sh
# The fast loop: a few tools, all lines at the same time, on this computer.
#   bench/quick.sh [rounds] [tools]
# Each line has its own sandbox, so they do not disturb each other much. For
# the record, use the benchmark workflow, which races everyone one by one.
n=${1:-1}; tool=${2:-superf}; dir=$(mktemp -d); IFS=,
for line in ${LINES_:-Cable,Slow DSL,4G,cafe,low orbit,high orbit,continent,per connection,at most}; do
  unshare -Urnm sh -c "mount -t tmpfs none /run && TMPDIR=/run exec python3 -u bench/lines.py --rounds $n --tool '$tool' --what '${WHAT:-document,app,call}' --line '$line' --out '$dir/$line.json'" > "$dir/$line.txt" 2>&1 &
done
wait
cat "$dir"/*.txt | grep -v '^$'
python3 bench/score.py "$dir" | head -$((3 + $(echo "$tool" | tr ',' '\n' | wc -l)))
rm -rf "$dir"
