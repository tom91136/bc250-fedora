FEDORA  := 44 45
VERSION := 0.1.0

top := $(CURDIR)/build/work

.PHONY: all releases test clean

all:
	rm -rf $(top) build/rpms build/srpms
	mkdir -p $(top)/SOURCES build/rpms build/srpms
	tar -czf $(top)/SOURCES/bc250-$(VERSION).tar.gz --exclude=target \
		--transform 's,^,bc250-$(VERSION)/,' LICENSE LICENSES dkms kernel userspace
	for spec in dkms/*.spec userspace/*.spec; do \
		rpmbuild --define "_topdir $(top)" --define "pkg_version $(VERSION)" -ba $$spec || exit; \
	done
	cp $(top)/RPMS/*/*.rpm build/rpms/
	cp $(top)/SRPMS/*.src.rpm build/srpms/

releases:
	@echo $(FEDORA)

build/board: tests/board.cpp
	mkdir -p $(@D)
	g++ -std=c++20 -Wall -Wextra -Werror -O2 -o $@ $< -lOpenCL

build/hip: tests/hip.cpp
	mkdir -p $(@D)
	hipcc --offload-arch=gfx1013 -std=c++20 -Wall -Wextra -Werror -O2 -o $@ $< -lamdhip64

test: build/board $(if $(shell command -v hipcc),build/hip)
	$<

clean:
	rm -rf build
