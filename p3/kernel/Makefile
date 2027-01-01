obj-m := aerop3.o
ifneq ($(KERNELRELEASE),)
# Include distro backports that change the IPv4 UDP tunnel helper signature.
ifneq ($(shell grep -s -w ipcb_flags $(srctree)/include/net/udp_tunnel.h),)
ccflags-y += -DAP3_UDP_IPCB_FLAGS
endif
endif
KDIR ?= /lib/modules/$(shell uname -r)/build
all:
	$(MAKE) -C $(KDIR) M=$(CURDIR) modules
clean:
	$(MAKE) -C $(KDIR) M=$(CURDIR) clean
