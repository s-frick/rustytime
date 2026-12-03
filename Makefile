
build:
	@cargo build

# Runs the self-check of the web app's timeline math (needs node).
check-web:
	@(sed -n '/^\/\/ tl-pure/,/^\/\/ tl-end/p' src/web/index.html; echo 'tlCheck()') | node && echo ok

watch:
	@cargo watch -c -w src -x build
