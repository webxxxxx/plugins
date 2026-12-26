/* C 协议壳接管测试夹具：验证 handler stdin 为空、子进程与插件自身 stdout 不污染协议。 */
#include "../svcd_plugin.h"

static svcd_outcome handle_call(const char *name, const char *args_json, void *user) {
    (void)args_json;
    (void)user;
    if (strcmp(name, "echo") == 0) {
        return svcd_text("hello");
    }
    if (strcmp(name, "read") == 0) {
        char line[128];
        if (fgets(line, sizeof(line), stdin) == NULL) {
            return svcd_text("read:eof");
        }
        return svcd_text("read:stolen");
    }
    if (strcmp(name, "token") == 0) {
        const char *token = getenv("SVCD_PLUGIN_TOKEN");
        return svcd_text((token == NULL || token[0] == '\0') ? "token:absent" : "token:present");
    }
    if (strcmp(name, "spawn") == 0) {
#ifdef _WIN32
        (void)system("echo child-stdout-noise");
#else
        (void)system("sh -c 'echo child-stdout-noise'");
#endif
        printf("stray-from-plugin\n");
        return svcd_text("spawned");
    }
    return svcd_error("unknown capability");
}

int main(void) {
    static const char *const capabilities[] = {"echo", "read", "token", "spawn", NULL};
    svcd_context context;
    svcd_context_init(&context);
    return svcd_serve(&context, handle_call, NULL, capabilities);
}
