/* net/TLS probe 用 dlopen ローダ（implement/12）: .so の probe_http / probe_tls を呼び、
 * 戻り値（正=受信バイト数・負=失敗段階コード）と応答先頭を表示する。API19 clang でビルド。 */
#include <stdio.h>
#include <string.h>
#include <dlfcn.h>

typedef int (*probe_fn)(unsigned char *, int);

static void run(void *h, const char *name) {
    unsigned char buf[512];
    probe_fn fn = (probe_fn)dlsym(h, name);
    if (!fn) {
        printf("%s: dlsym failed: %s\n", name, dlerror());
        return;
    }
    memset(buf, 0, sizeof(buf));
    int rc = fn(buf, (int)sizeof(buf) - 1);
    printf("%s rc = %d\n", name, rc);
    if (rc < 0 && buf[0])
        printf("  note: %s\n", (char *)buf);
    if (rc > 0) {
        /* 応答先頭を表示（非印字は '.' に潰す） */
        int n = rc < (int)sizeof(buf) - 1 ? rc : (int)sizeof(buf) - 1;
        for (int i = 0; i < n; i++)
            if (buf[i] != '\r' && buf[i] != '\n' && (buf[i] < 0x20 || buf[i] > 0x7e))
                buf[i] = '.';
        printf("---- %s head ----\n%.*s\n----\n", name, n, buf);
    }
}

int main(int argc, char **argv) {
    if (argc < 2) {
        fprintf(stderr, "usage: %s <lib.so> [http|tls|all]\n", argv[0]);
        return 2;
    }
    void *h = dlopen(argv[1], RTLD_NOW);
    if (!h) {
        fprintf(stderr, "dlopen failed: %s\n", dlerror());
        return 1;
    }
    printf("dlopen OK: %s\n", argv[1]);
    const char *mode = argc >= 3 ? argv[2] : "all";
    if (!strcmp(mode, "http") || !strcmp(mode, "all"))
        run(h, "probe_http");
    if (!strcmp(mode, "tls") || !strcmp(mode, "all"))
        run(h, "probe_tls");
    if (!strcmp(mode, "badtls") || !strcmp(mode, "all"))
        run(h, "probe_tls_badhost");
    if (!strcmp(mode, "parse") || !strcmp(mode, "all"))
        run(h, "probe_http_parse");
    if (!strcmp(mode, "httpmin") || !strcmp(mode, "all"))
        run(h, "probe_httpmin");
    return 0;
}
