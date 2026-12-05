# loophole

Windows and Linux VMs that share the host's AMD GPU at near-native speed. The guest runs Mesa's
AMD drivers and builds real command buffers for the GPU. The host only manages memory, submissions and fences, through
QEMU and virglrenderer's amdgpu native context. Frames reach the host compositor as dma-bufs,
without copies.

## Requirements

You need an AMD Radeon graphics card running on Linux's `amdgpu` driver. Nothing is passed
through: your desktop keeps using the card while your VMs share it. With more than one card, VMs
use the first.

The host needs Linux 6.13 or newer, the first release that lets KVM map the card's memory into a
VM. loophole also needs its patched QEMU and virglrenderer (`nix/qemu`, `nix/virglrenderer`),
which the Nix package builds for you.

In your BIOS, turn on SVM (AMD CPUs) or VT-x (Intel CPUs). To hand whole devices to a VM, such as
an NVMe drive or a USB controller, turn on the IOMMU as well: AMD-Vi or VT-d.

You will also need an installation ISO: Windows 11, Windows 10 or a Linux distribution that
meets the [Linux guest requirements](#linux-guests).

| Tested GPU | Architecture | Status |
| --- | --- | --- |
| Radeon RX 9070 XT | RDNA 4 | Works |

Other cards haven't been tested yet.

With Nix, `nix run .` opens the app. `loophole check` tells you what your machine is missing.

## Benchmarks

Loophole running Unigine Superposition 1.1, 1920 × 1080, Extreme shaders and
vsync off, on a Radeon RX 9070 XT. 

| Host (106.1 FPS) | Windows Guest (99.5 FPS) |
| --- | --- |
| ![Superposition running on the host](resources/superposition-host.png) | ![Superposition running in the windows guest](resources/superposition-guest.png) |

## Linux guests

Pick Linux as the system when you create a VM. The guest uses the native context with stock
Mesa, radeonsi for OpenGL and RADV for Vulkan, on the kernel's `virtio_gpu` driver, so nothing
has to be installed in it. loophole offers Linux guests no driver disc, Hyper-V enlightenments or
shared clipboard.

The guest needs Linux 6.14 or newer and Mesa 25.0 or newer built with its amdgpu virtio backend,
which Mesa leaves off by default. As of December 2026:

| Distribution | Mesa with amdgpu virtio |
| --- | --- |
| Arch Linux, CachyOS, NixOS | Yes |
| Gentoo | With `USE=virtio` |
| Fedora, Debian, Ubuntu, openSUSE | No |

In the guest, `eglinfo -B` should name your card with radeonsi and `vulkaninfo --summary` with
RADV. If they show virgl or llvmpipe instead, the guest's Mesa lacks the backend.

### Easy Anti-Cheat on CachyOS

CachyOS's `eac-setup` boots its signed `linux-cachyos-eac` kernel with Secure Boot, a TPM and an
IOMMU. To set it up in a VM:

1. Keep the TPM on and turn on the Virtual IOMMU under Boot. The guest's disks, network adapters
   and GPU then reach memory through an emulated Intel IOMMU, which costs some disk and network
   speed.
2. Install CachyOS. loophole's firmware starts in Secure Boot setup mode, so `eac-setup` can
   enroll its keys from inside the guest.
3. Run `sudo eac-setup`. It asks you to turn on Secure Boot in the firmware settings, but
   loophole's firmware turns it on by itself once the keys are enrolled.
4. Run `sudo eac-setup boot` to restart into the EAC kernel, and check it with
   `sudo eac-status`.

Whether Easy Anti-Cheat lets a game run in a VM is up to Epic and the game.

## NixOS module

```nix
{
  imports = [ loophole.nixosModules.default ];
  programs.loophole = {
    enable = true;
    users = [ "alice" ];

    # Optional, for passing host hardware to VMs.
    blockDevices = [ "nvme-Samsung_SSD_990_PRO_2TB_S7KHNJ0X123456X" ];
    usbDevices = [ "046d:c52b" ];

    vfio = {
      enable = true;
      devices = [ "0000:0b:00.0" ];
    };

    hugepages = {
      size = "1G";
      count = 16;
    };
  };
}
```

`users` get the `kvm` and `render` groups. `vfio` turns on the IOMMU, gives the listed PCI devices
to vfio-pci at boot and lifts the users' locked-memory limit. `blockDevices` and `usbDevices` give
the users access to those disks and devices, and `hugepages` reserves a pool at boot.

A VM joins the LAN through a TAP device on a bridge, both set up in your NixOS config:

```nix
networking = {
    bridges.br0.interfaces = [ "enp5s0" "tap-win11" ];
    interfaces.tap-win11 = {
        virtual = true;
        virtualType = "tap";
        virtualOwner = "alice";
    };
};
```
