# cc-manager: build, test and install.
#   make                 build the release binary
#   make test            run the tests (the tmux test needs tmux)
#   make install         install to $(DESTDIR)$(PREFIX); run `make` first
PREFIX ?= /usr/local
DESTDIR ?=
CARGO ?= cargo

bin = target/release/cc-manager
doc = $(DESTDIR)$(PREFIX)/share/doc/cc-manager

.PHONY: build test completions install uninstall clean

build:
	$(CARGO) build --release --locked

test:
	$(CARGO) test --workspace --locked

# Regenerate the completion scripts after changing the command line.
completions: build
	$(bin) completions bash > completions/cc-manager.bash
	$(bin) completions zsh > completions/_cc-manager
	$(bin) completions fish > completions/cc-manager.fish

install:
	install -Dm755 $(bin) $(DESTDIR)$(PREFIX)/bin/cc-manager
	install -Dm644 completions/cc-manager.bash $(DESTDIR)$(PREFIX)/share/bash-completion/completions/cc-manager
	install -Dm644 completions/_cc-manager $(DESTDIR)$(PREFIX)/share/zsh/site-functions/_cc-manager
	install -Dm644 completions/cc-manager.fish $(DESTDIR)$(PREFIX)/share/fish/vendor_completions.d/cc-manager.fish
	install -Dm644 data/config.example.toml data/tmux.example.conf -t $(doc)

uninstall:
	rm -f $(DESTDIR)$(PREFIX)/bin/cc-manager
	rm -f $(DESTDIR)$(PREFIX)/share/bash-completion/completions/cc-manager
	rm -f $(DESTDIR)$(PREFIX)/share/zsh/site-functions/_cc-manager
	rm -f $(DESTDIR)$(PREFIX)/share/fish/vendor_completions.d/cc-manager.fish
	rm -rf $(doc)

clean:
	$(CARGO) clean
