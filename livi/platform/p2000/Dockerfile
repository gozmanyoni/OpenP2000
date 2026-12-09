FROM opennbt-ui-verify:local
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    gcc-arm-linux-gnueabihf g++-arm-linux-gnueabihf libc6-dev-armhf-cross \
    ffmpeg qemu-user-static && rm -rf /var/lib/apt/lists/*
WORKDIR /src
