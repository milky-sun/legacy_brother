/* dlopen ローダ: 実機（/data/local/tmp）で .so を開き JNI 関数を直接呼ぶ。
 * JNIEnv は使わない関数のみ（NULL を渡す）。API19 clang でビルドする。 */
#include <stdio.h>
#include <dlfcn.h>

typedef int (*fn_ii)(void *, void *, int, int);
typedef int (*fn_i)(void *, void *, int);
typedef int (*fn_v)(void *, void *);

int main(int argc, char **argv) {
    if (argc < 2) {
        fprintf(stderr, "usage: %s <lib.so>\n", argv[0]);
        return 2;
    }
    void *h = dlopen(argv[1], RTLD_NOW);
    if (!h) {
        fprintf(stderr, "dlopen failed: %s\n", dlerror());
        return 1;
    }
    printf("dlopen OK: %s\n", argv[1]);

    fn_ii add = (fn_ii)dlsym(h, "Java_jp_legacybrother_hello_NativeLib_add");
    if (add)
        printf("add(20,22) = %d\n", add(0, 0, 20, 22));

    fn_i sum = (fn_i)dlsym(h, "Java_jp_legacybrother_hello_NativeLib_sum");
    if (sum)
        printf("sum(0..10) = %d\n", sum(0, 0, 10));

    fn_v pc = (fn_v)dlsym(h, "Java_jp_legacybrother_hello_NativeLib_parseCount");
    if (pc)
        printf("parseCount() = %d\n", pc(0, 0));

    fn_v sha = (fn_v)dlsym(h, "Java_jp_legacybrother_hello_NativeLib_sha");
    if (sha)
        printf("sha256 first4 = %08x\n", (unsigned)sha(0, 0));

    return 0;
}
