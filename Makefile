
build:
	@cargo build

# Runs the self-check of the web app's timeline math (needs node).
check-web:
	@(sed -n '/^\/\/ tl-pure/,/^\/\/ tl-end/p' src/web/index.html; echo 'tlCheck()') | node && echo ok

# Module structure of the library (modules, types, traits and who uses whom) as a page
# to open in a browser: drag nodes apart, collapse to modules, hover for neighbours.
graph:
	@cargo modules dependencies --lib --no-externs --no-sysroot --no-fns > target/graph.dot
	@sed -e '/^__DOT__$$/{r target/graph.dot' -e 'd}' tools/graph.html > target/graph.html && echo target/graph.html

watch:
	@cargo watch -c -w src -x build
