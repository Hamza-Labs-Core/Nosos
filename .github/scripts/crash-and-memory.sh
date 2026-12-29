#!/usr/bin/env bash
# Start the real app and the editor in every way they are used, and measure
# them. The arguments go to cargo: --release, or nothing for a debug build. The
# table goes to the summary of the run, also when a gate fails.
set -uo pipefail
display=()
if [ "$RUNNER_OS" = Linux ]; then
  display=(xvfb-run -a -s "-screen 0 1600x1000x24")
fi
out="$RUNNER_TEMP/memory.txt"
# All packages, as in the other runs: with one alone, cargo would choose other
# features and compile everything again.
${display[@]+"${display[@]}"} cargo test "$@" --locked -j 4 --test crash_and_memory -- \
  --ignored --nocapture --test-threads=1 2>&1 | tee "$out"
status=$?
{
  echo "### Peak memory on $RUNNER_OS"
  echo
  echo "| Build | What ran | Peak MiB | Range MiB |"
  echo "| --- | --- | ---: | ---: |"
  sed -n 's/^memory //p' "$out"
  echo
} >> "$GITHUB_STEP_SUMMARY"
exit $status
