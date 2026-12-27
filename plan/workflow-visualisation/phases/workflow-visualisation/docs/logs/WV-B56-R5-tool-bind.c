#include <arpa/inet.h>
#include <netinet/in.h>
#include <sys/socket.h>

static int bind_fixture(int socket, const struct sockaddr *address, socklen_t address_length) {
    if (address != 0 && address_length >= sizeof(struct sockaddr_in) &&
        address->sa_family == AF_INET) {
        struct sockaddr_in local = *(const struct sockaddr_in *)address;
        if (local.sin_addr.s_addr == htonl(INADDR_ANY) && local.sin_port == htons(3001)) {
            local.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
            local.sin_port = htons(53626);
            return bind(socket, (const struct sockaddr *)&local, sizeof(local));
        }
    }
    return bind(socket, address, address_length);
}

__attribute__((used)) static const struct {
    const void *replacement;
    const void *original;
} local_bind __attribute__((section("__DATA,__interpose"))) = {
    (const void *)bind_fixture, (const void *)bind,
};
