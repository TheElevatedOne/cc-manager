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

# Written without `install -D`, which the install of macOS does not have.
share = $(DESTDIR)$(PREFIX)/share
install:
	install -d $(DESTDIR)$(PREFIX)/bin $(share)/bash-completion/completions \
		$(share)/zsh/site-functions $(share)/fish/vendor_completions.d $(doc)
	install -m755 $(bin) $(DESTDIR)$(PREFIX)/bin/cc-manager
	install -m644 completions/cc-manager.bash $(share)/bash-completion/completions/cc-manager
	install -m644 completions/_cc-manager $(share)/zsh/site-functions/_cc-manager
	install -m644 completions/cc-manager.fish $(share)/fish/vendor_completions.d/cc-manager.fish
	install -m644 data/config.example.toml data/tmux.example.conf $(doc)

uninstall:
	rm -f $(DESTDIR)$(PREFIX)/bin/cc-manager
	rm -f $(DESTDIR)$(PREFIX)/share/bash-completion/completions/cc-manager
	rm -f $(DESTDIR)$(PREFIX)/share/zsh/site-functions/_cc-manager
	rm -f $(DESTDIR)$(PREFIX)/share/fish/vendor_completions.d/cc-manager.fish
	rm -rf $(doc)

clean:
	$(CARGO) clean
