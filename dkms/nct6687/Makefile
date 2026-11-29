KVER ?= $(shell uname -r)
KDIR ?= /lib/modules/$(KVER)/build

obj-m += nct6687.o

default: modules
modules:
	$(MAKE) -C $(KDIR) M=$(CURDIR) modules

clean:
	$(MAKE) -C $(KDIR) M=$(CURDIR) clean
