#ifndef MOJI_PROTOCOL_H
#define MOJI_PROTOCOL_H

#include <errno.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <unistd.h>

#define MOJI_IPC_MAGIC 0x4D4F4A49u /* "MOJI" */
#define MOJI_MAX_FONTS 512u
#define MOJI_MAX_PATH_LEN 256u
#define MOJI_MAX_PKG_LEN 256u
#define MOJI_IPC_TIMEOUT_MS 500

struct moji_ipc_request {
    uint32_t magic;
    uint32_t flags;
    uint16_t pkg_len;
    uint16_t reserved;
};

struct moji_ipc_response {
    uint32_t magic;
    uint8_t should_preload;
    uint8_t reserved[3];
    uint32_t count;
};

static inline void moji_set_socket_timeout(int fd, int timeout_ms) {
    if (fd < 0 || timeout_ms <= 0) {
        return;
    }
    struct timeval tv;
    tv.tv_sec = timeout_ms / 1000;
    tv.tv_usec = (timeout_ms % 1000) * 1000;
    (void)setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
    (void)setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, sizeof(tv));
}

static inline bool moji_read_exact(int fd, void *buf, size_t len) {
    uint8_t *p = (uint8_t *)buf;
    size_t done = 0;
    while (done < len) {
        ssize_t n = read(fd, p + done, len - done);
        if (n < 0) {
            if (errno == EINTR) {
                continue;
            }
            return false;
        }
        if (n == 0) {
            return false;
        }
        done += (size_t)n;
    }
    return true;
}

static inline bool moji_write_exact(int fd, const void *buf, size_t len) {
    const uint8_t *p = (const uint8_t *)buf;
    size_t done = 0;
    while (done < len) {
        ssize_t n = write(fd, p + done, len - done);
        if (n < 0) {
            if (errno == EINTR) {
                continue;
            }
            return false;
        }
        done += (size_t)n;
    }
    return true;
}

#endif /* MOJI_PROTOCOL_H */
