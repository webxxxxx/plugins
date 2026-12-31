/* webxui_app_runtime.h - WebXUI 标准应用后端的 C SDK 运行时。
 *
 * 在 svcd_plugin.h 之后包含。实现与 Rust webxui-app-runtime 一致的默认能力：
 *   ping / state（load/save/delete/get/set/patch）/ bootstrap（排队 turso.migrate）。
 * 状态文件在 <plugin_dir>/data/state/state.json；bootstrap 通过 SDK 的排队
 * svcd.call 发出后立即返回，由宿主在 postInstall hook 返回后调度。
 *
 * 模板入口：
 *   svcd_context context;
 *   svcd_context_init(&context);
 *   webxui_app_init(&context);
 *   return svcd_serve(&context, webxui_app_handle, NULL, CAPABILITIES);
 * 自定义能力可在自己的 handler 里先调用 webxui_app_is_builtin / webxui_app_handle。
 */
#ifndef WEBXUI_APP_RUNTIME_H
#define WEBXUI_APP_RUNTIME_H

#include <ctype.h>
#include <errno.h>
#include <limits.h>
#ifdef _WIN32
#include <direct.h>
#include <process.h>
#else
#include <sys/stat.h>
#include <unistd.h>
#endif

static char webxui_data_dir[512];

static void *webxui_alloc(size_t size) {
    void *ptr = malloc(size == 0 ? 1 : size);
    if (ptr == NULL) {
        abort();
    }
    return ptr;
}

static void *webxui_realloc(void *ptr, size_t size) {
    void *next = realloc(ptr, size == 0 ? 1 : size);
    if (next == NULL) {
        abort();
    }
    return next;
}

static char *webxui_strndup(const char *text, size_t len) {
    char *copy = (char *)webxui_alloc(len + 1);
    if (len > 0) {
        memcpy(copy, text, len);
    }
    copy[len] = '\0';
    return copy;
}

typedef struct {
    char *data;
    size_t len;
    size_t cap;
} webxui_buffer;

static void webxui_buffer_init(webxui_buffer *buffer) {
    buffer->data = NULL;
    buffer->len = 0;
    buffer->cap = 0;
}

static void webxui_buffer_reserve(webxui_buffer *buffer, size_t extra) {
    if (buffer->len + extra + 1 <= buffer->cap) {
        return;
    }
    size_t cap = buffer->cap == 0 ? 128 : buffer->cap;
    while (cap < buffer->len + extra + 1) {
        cap *= 2;
    }
    buffer->data = (char *)webxui_realloc(buffer->data, cap);
    buffer->cap = cap;
}

static void webxui_buffer_putc(webxui_buffer *buffer, char ch) {
    webxui_buffer_reserve(buffer, 1);
    buffer->data[buffer->len++] = ch;
    buffer->data[buffer->len] = '\0';
}

static void webxui_buffer_putn(webxui_buffer *buffer, const char *text, size_t len) {
    webxui_buffer_reserve(buffer, len);
    if (len > 0) {
        memcpy(buffer->data + buffer->len, text, len);
    }
    buffer->len += len;
    buffer->data[buffer->len] = '\0';
}

static void webxui_buffer_puts(webxui_buffer *buffer, const char *text) {
    webxui_buffer_putn(buffer, text, strlen(text));
}

typedef enum {
    WEBXUI_JSON_NULL = 0,
    WEBXUI_JSON_BOOL,
    WEBXUI_JSON_NUMBER,
    WEBXUI_JSON_STRING,
    WEBXUI_JSON_ARRAY,
    WEBXUI_JSON_OBJECT
} webxui_json_type;

typedef struct webxui_json webxui_json;

typedef struct webxui_json_member {
    char *key;
    size_t key_len;
    webxui_json *value;
    struct webxui_json_member *next;
} webxui_json_member;

struct webxui_json {
    webxui_json_type type;
    union {
        int boolean;
        struct {
            char *text;
            size_t len;
        } literal;
        struct {
            webxui_json **items;
            size_t len;
            size_t cap;
        } array;
        struct {
            webxui_json_member *head;
            webxui_json_member *tail;
        } object;
    } as;
};

static webxui_json *webxui_json_new(webxui_json_type type) {
    webxui_json *value = (webxui_json *)calloc(1, sizeof(webxui_json));
    if (value == NULL) {
        abort();
    }
    value->type = type;
    return value;
}

static webxui_json *webxui_json_null(void) {
    return webxui_json_new(WEBXUI_JSON_NULL);
}

static webxui_json *webxui_json_bool(int boolean) {
    webxui_json *value = webxui_json_new(WEBXUI_JSON_BOOL);
    value->as.boolean = boolean ? 1 : 0;
    return value;
}

static webxui_json *webxui_json_text(webxui_json_type type, const char *text, size_t len) {
    webxui_json *value = webxui_json_new(type);
    value->as.literal.text = webxui_strndup(text == NULL ? "" : text, len);
    value->as.literal.len = len;
    return value;
}

static webxui_json *webxui_json_string(const char *text) {
    return webxui_json_text(WEBXUI_JSON_STRING, text == NULL ? "" : text,
                            text == NULL ? 0 : strlen(text));
}

static void webxui_json_free(webxui_json *value) {
    if (value == NULL) {
        return;
    }
    if (value->type == WEBXUI_JSON_STRING || value->type == WEBXUI_JSON_NUMBER) {
        free(value->as.literal.text);
    } else if (value->type == WEBXUI_JSON_ARRAY) {
        for (size_t i = 0; i < value->as.array.len; i++) {
            webxui_json_free(value->as.array.items[i]);
        }
        free(value->as.array.items);
    } else if (value->type == WEBXUI_JSON_OBJECT) {
        webxui_json_member *member = value->as.object.head;
        while (member != NULL) {
            webxui_json_member *next = member->next;
            free(member->key);
            webxui_json_free(member->value);
            free(member);
            member = next;
        }
    }
    free(value);
}

static webxui_json *webxui_json_clone(const webxui_json *value) {
    if (value == NULL) {
        return NULL;
    }
    webxui_json *copy = webxui_json_new(value->type);
    if (value->type == WEBXUI_JSON_BOOL) {
        copy->as.boolean = value->as.boolean;
    } else if (value->type == WEBXUI_JSON_STRING || value->type == WEBXUI_JSON_NUMBER) {
        copy->as.literal.text = webxui_strndup(value->as.literal.text, value->as.literal.len);
        copy->as.literal.len = value->as.literal.len;
    } else if (value->type == WEBXUI_JSON_ARRAY) {
        for (size_t i = 0; i < value->as.array.len; i++) {
            webxui_json *item = webxui_json_clone(value->as.array.items[i]);
            if (copy->as.array.len == copy->as.array.cap) {
                size_t cap = copy->as.array.cap == 0 ? 4 : copy->as.array.cap * 2;
                copy->as.array.items =
                    (webxui_json **)webxui_realloc(copy->as.array.items, cap * sizeof(webxui_json *));
                copy->as.array.cap = cap;
            }
            copy->as.array.items[copy->as.array.len++] = item;
        }
    } else if (value->type == WEBXUI_JSON_OBJECT) {
        for (webxui_json_member *member = value->as.object.head; member != NULL;
             member = member->next) {
            webxui_json_member *item =
                (webxui_json_member *)calloc(1, sizeof(webxui_json_member));
            if (item == NULL) {
                abort();
            }
            item->key = webxui_strndup(member->key, member->key_len);
            item->key_len = member->key_len;
            item->value = webxui_json_clone(member->value);
            if (copy->as.object.tail == NULL) {
                copy->as.object.head = item;
            } else {
                copy->as.object.tail->next = item;
            }
            copy->as.object.tail = item;
        }
    }
    return copy;
}

static webxui_json_member *webxui_object_member(webxui_json *object, const char *key) {
    if (object == NULL || object->type != WEBXUI_JSON_OBJECT) {
        return NULL;
    }
    size_t len = strlen(key);
    for (webxui_json_member *member = object->as.object.head; member != NULL;
         member = member->next) {
        if (member->key_len == len && memcmp(member->key, key, len) == 0) {
            return member;
        }
    }
    return NULL;
}

static webxui_json *webxui_object_get(webxui_json *object, const char *key) {
    webxui_json_member *member = webxui_object_member(object, key);
    return member == NULL ? NULL : member->value;
}

static void webxui_object_set_n(webxui_json *object, const char *key, size_t key_len,
                                webxui_json *value) {
    if (object == NULL || object->type != WEBXUI_JSON_OBJECT) {
        webxui_json_free(value);
        return;
    }
    for (webxui_json_member *member = object->as.object.head; member != NULL;
         member = member->next) {
        if (member->key_len == key_len && memcmp(member->key, key, key_len) == 0) {
            webxui_json_free(member->value);
            member->value = value;
            return;
        }
    }
    webxui_json_member *member = (webxui_json_member *)calloc(1, sizeof(webxui_json_member));
    if (member == NULL) {
        abort();
    }
    member->key = webxui_strndup(key, key_len);
    member->key_len = key_len;
    member->value = value;
    if (object->as.object.tail == NULL) {
        object->as.object.head = member;
    } else {
        object->as.object.tail->next = member;
    }
    object->as.object.tail = member;
}

static void webxui_object_set(webxui_json *object, const char *key, webxui_json *value) {
    webxui_object_set_n(object, key, strlen(key), value);
}

static void webxui_object_remove(webxui_json *object, const char *key) {
    if (object == NULL || object->type != WEBXUI_JSON_OBJECT) {
        return;
    }
    size_t len = strlen(key);
    webxui_json_member *previous = NULL;
    webxui_json_member *member = object->as.object.head;
    while (member != NULL) {
        if (member->key_len == len && memcmp(member->key, key, len) == 0) {
            if (previous == NULL) {
                object->as.object.head = member->next;
            } else {
                previous->next = member->next;
            }
            if (object->as.object.tail == member) {
                object->as.object.tail = previous;
            }
            free(member->key);
            webxui_json_free(member->value);
            free(member);
            return;
        }
        previous = member;
        member = member->next;
    }
}

static void webxui_array_append(webxui_json *array, webxui_json *value) {
    if (array == NULL || array->type != WEBXUI_JSON_ARRAY) {
        webxui_json_free(value);
        return;
    }
    if (array->as.array.len == array->as.array.cap) {
        size_t cap = array->as.array.cap == 0 ? 4 : array->as.array.cap * 2;
        array->as.array.items =
            (webxui_json **)webxui_realloc(array->as.array.items, cap * sizeof(webxui_json *));
        array->as.array.cap = cap;
    }
    array->as.array.items[array->as.array.len++] = value;
}

/* --- JSON parser -------------------------------------------------------- */

typedef struct {
    const char *text;
    size_t len;
    size_t pos;
    int depth;
} webxui_parser;

static void webxui_skip_ws(webxui_parser *parser) {
    while (parser->pos < parser->len) {
        char ch = parser->text[parser->pos];
        if (ch != ' ' && ch != '\t' && ch != '\n' && ch != '\r') {
            break;
        }
        parser->pos++;
    }
}

static int webxui_hex_digit(char ch) {
    if (ch >= '0' && ch <= '9') {
        return ch - '0';
    }
    if (ch >= 'a' && ch <= 'f') {
        return ch - 'a' + 10;
    }
    if (ch >= 'A' && ch <= 'F') {
        return ch - 'A' + 10;
    }
    return -1;
}

static void webxui_put_utf8(webxui_buffer *buffer, unsigned int code) {
    if (code <= 0x7F) {
        webxui_buffer_putc(buffer, (char)code);
    } else if (code <= 0x7FF) {
        webxui_buffer_putc(buffer, (char)(0xC0 | (code >> 6)));
        webxui_buffer_putc(buffer, (char)(0x80 | (code & 0x3F)));
    } else if (code <= 0xFFFF) {
        webxui_buffer_putc(buffer, (char)(0xE0 | (code >> 12)));
        webxui_buffer_putc(buffer, (char)(0x80 | ((code >> 6) & 0x3F)));
        webxui_buffer_putc(buffer, (char)(0x80 | (code & 0x3F)));
    } else {
        webxui_buffer_putc(buffer, (char)(0xF0 | (code >> 18)));
        webxui_buffer_putc(buffer, (char)(0x80 | ((code >> 12) & 0x3F)));
        webxui_buffer_putc(buffer, (char)(0x80 | ((code >> 6) & 0x3F)));
        webxui_buffer_putc(buffer, (char)(0x80 | (code & 0x3F)));
    }
}

static int webxui_parse_hex4(webxui_parser *parser, unsigned int *out) {
    if (parser->pos + 4 > parser->len) {
        return 0;
    }
    unsigned int value = 0;
    for (int i = 0; i < 4; i++) {
        int digit = webxui_hex_digit(parser->text[parser->pos + (size_t)i]);
        if (digit < 0) {
            return 0;
        }
        value = (value << 4) | (unsigned int)digit;
    }
    parser->pos += 4;
    *out = value;
    return 1;
}

static char *webxui_parse_string(webxui_parser *parser, size_t *out_len) {
    if (parser->pos >= parser->len || parser->text[parser->pos] != '"') {
        return NULL;
    }
    parser->pos++;
    webxui_buffer buffer;
    webxui_buffer_init(&buffer);
    while (parser->pos < parser->len) {
        unsigned char ch = (unsigned char)parser->text[parser->pos++];
        if (ch == '"') {
            webxui_buffer_putc(&buffer, '\0');
            *out_len = buffer.len - 1;
            return buffer.data;
        }
        if (ch < 0x20) {
            free(buffer.data);
            return NULL;
        }
        if (ch != '\\') {
            webxui_buffer_putc(&buffer, (char)ch);
            continue;
        }
        if (parser->pos >= parser->len) {
            free(buffer.data);
            return NULL;
        }
        char esc = parser->text[parser->pos++];
        switch (esc) {
        case '"':
            webxui_buffer_putc(&buffer, '"');
            break;
        case '\\':
            webxui_buffer_putc(&buffer, '\\');
            break;
        case '/':
            webxui_buffer_putc(&buffer, '/');
            break;
        case 'b':
            webxui_buffer_putc(&buffer, '\b');
            break;
        case 'f':
            webxui_buffer_putc(&buffer, '\f');
            break;
        case 'n':
            webxui_buffer_putc(&buffer, '\n');
            break;
        case 'r':
            webxui_buffer_putc(&buffer, '\r');
            break;
        case 't':
            webxui_buffer_putc(&buffer, '\t');
            break;
        case 'u': {
            unsigned int code = 0;
            if (!webxui_parse_hex4(parser, &code)) {
                free(buffer.data);
                return NULL;
            }
            if (code >= 0xD800 && code <= 0xDBFF) {
                if (parser->pos + 2 > parser->len || parser->text[parser->pos] != '\\' ||
                    parser->text[parser->pos + 1] != 'u') {
                    free(buffer.data);
                    return NULL;
                }
                parser->pos += 2;
                unsigned int low = 0;
                if (!webxui_parse_hex4(parser, &low) || low < 0xDC00 || low > 0xDFFF) {
                    free(buffer.data);
                    return NULL;
                }
                code = 0x10000 + ((code - 0xD800) << 10) + (low - 0xDC00);
            } else if (code >= 0xDC00 && code <= 0xDFFF) {
                free(buffer.data);
                return NULL;
            }
            webxui_put_utf8(&buffer, code);
            break;
        }
        default:
            free(buffer.data);
            return NULL;
        }
    }
    free(buffer.data);
    return NULL;
}

static webxui_json *webxui_parse_value(webxui_parser *parser);

static webxui_json *webxui_parse_number(webxui_parser *parser) {
    size_t start = parser->pos;
    if (parser->pos < parser->len && parser->text[parser->pos] == '-') {
        parser->pos++;
    }
    if (parser->pos >= parser->len) {
        return NULL;
    }
    if (parser->text[parser->pos] == '0') {
        parser->pos++;
    } else if (parser->text[parser->pos] >= '1' && parser->text[parser->pos] <= '9') {
        while (parser->pos < parser->len && isdigit((unsigned char)parser->text[parser->pos])) {
            parser->pos++;
        }
    } else {
        return NULL;
    }
    if (parser->pos < parser->len && parser->text[parser->pos] == '.') {
        parser->pos++;
        if (parser->pos >= parser->len ||
            !isdigit((unsigned char)parser->text[parser->pos])) {
            return NULL;
        }
        while (parser->pos < parser->len && isdigit((unsigned char)parser->text[parser->pos])) {
            parser->pos++;
        }
    }
    if (parser->pos < parser->len &&
        (parser->text[parser->pos] == 'e' || parser->text[parser->pos] == 'E')) {
        parser->pos++;
        if (parser->pos < parser->len &&
            (parser->text[parser->pos] == '+' || parser->text[parser->pos] == '-')) {
            parser->pos++;
        }
        if (parser->pos >= parser->len ||
            !isdigit((unsigned char)parser->text[parser->pos])) {
            return NULL;
        }
        while (parser->pos < parser->len && isdigit((unsigned char)parser->text[parser->pos])) {
            parser->pos++;
        }
    }
    webxui_json *value = webxui_json_new(WEBXUI_JSON_NUMBER);
    value->as.literal.text = webxui_strndup(parser->text + start, parser->pos - start);
    value->as.literal.len = parser->pos - start;
    return value;
}

static int webxui_parse_literal(webxui_parser *parser, const char *literal) {
    size_t len = strlen(literal);
    if (parser->pos + len > parser->len ||
        memcmp(parser->text + parser->pos, literal, len) != 0) {
        return 0;
    }
    parser->pos += len;
    return 1;
}

static webxui_json *webxui_parse_value(webxui_parser *parser) {
    if (parser->depth > 512) {
        return NULL;
    }
    webxui_skip_ws(parser);
    if (parser->pos >= parser->len) {
        return NULL;
    }
    char ch = parser->text[parser->pos];
    if (ch == '"') {
        size_t len = 0;
        char *text = webxui_parse_string(parser, &len);
        if (text == NULL) {
            return NULL;
        }
        webxui_json *value = webxui_json_new(WEBXUI_JSON_STRING);
        value->as.literal.text = text;
        value->as.literal.len = len;
        return value;
    }
    if (ch == '-' || (ch >= '0' && ch <= '9')) {
        return webxui_parse_number(parser);
    }
    if (ch == 't') {
        return webxui_parse_literal(parser, "true") ? webxui_json_bool(1) : NULL;
    }
    if (ch == 'f') {
        return webxui_parse_literal(parser, "false") ? webxui_json_bool(0) : NULL;
    }
    if (ch == 'n') {
        return webxui_parse_literal(parser, "null") ? webxui_json_null() : NULL;
    }
    if (ch == '[') {
        parser->pos++;
        parser->depth++;
        webxui_json *array = webxui_json_new(WEBXUI_JSON_ARRAY);
        webxui_skip_ws(parser);
        if (parser->pos < parser->len && parser->text[parser->pos] == ']') {
            parser->pos++;
            parser->depth--;
            return array;
        }
        while (1) {
            webxui_json *item = webxui_parse_value(parser);
            if (item == NULL) {
                webxui_json_free(array);
                parser->depth--;
                return NULL;
            }
            webxui_array_append(array, item);
            webxui_skip_ws(parser);
            if (parser->pos >= parser->len) {
                webxui_json_free(array);
                parser->depth--;
                return NULL;
            }
            if (parser->text[parser->pos] == ']') {
                parser->pos++;
                parser->depth--;
                return array;
            }
            if (parser->text[parser->pos] != ',') {
                webxui_json_free(array);
                parser->depth--;
                return NULL;
            }
            parser->pos++;
        }
    }
    if (ch == '{') {
        parser->pos++;
        parser->depth++;
        webxui_json *object = webxui_json_new(WEBXUI_JSON_OBJECT);
        webxui_skip_ws(parser);
        if (parser->pos < parser->len && parser->text[parser->pos] == '}') {
            parser->pos++;
            parser->depth--;
            return object;
        }
        while (1) {
            webxui_skip_ws(parser);
            size_t key_len = 0;
            char *key = webxui_parse_string(parser, &key_len);
            if (key == NULL) {
                webxui_json_free(object);
                parser->depth--;
                return NULL;
            }
            webxui_skip_ws(parser);
            if (parser->pos >= parser->len || parser->text[parser->pos] != ':') {
                free(key);
                webxui_json_free(object);
                parser->depth--;
                return NULL;
            }
            parser->pos++;
            webxui_json *value = webxui_parse_value(parser);
            if (value == NULL) {
                free(key);
                webxui_json_free(object);
                parser->depth--;
                return NULL;
            }
            webxui_object_set_n(object, key, key_len, value);
            free(key);
            webxui_skip_ws(parser);
            if (parser->pos >= parser->len) {
                webxui_json_free(object);
                parser->depth--;
                return NULL;
            }
            if (parser->text[parser->pos] == '}') {
                parser->pos++;
                parser->depth--;
                return object;
            }
            if (parser->text[parser->pos] != ',') {
                webxui_json_free(object);
                parser->depth--;
                return NULL;
            }
            parser->pos++;
        }
    }
    return NULL;
}

static webxui_json *webxui_parse_json(const char *text, size_t len) {
    webxui_parser parser;
    parser.text = text;
    parser.len = len;
    parser.pos = 0;
    parser.depth = 0;
    webxui_json *value = webxui_parse_value(&parser);
    if (value == NULL) {
        return NULL;
    }
    webxui_skip_ws(&parser);
    if (parser.pos != parser.len) {
        webxui_json_free(value);
        return NULL;
    }
    return value;
}

/* --- JSON serializer ---------------------------------------------------- */

static void webxui_write_escaped(webxui_buffer *buffer, const char *text, size_t len) {
    webxui_buffer_putc(buffer, '"');
    for (size_t i = 0; i < len; i++) {
        unsigned char ch = (unsigned char)text[i];
        switch (ch) {
        case '"':
            webxui_buffer_puts(buffer, "\\\"");
            break;
        case '\\':
            webxui_buffer_puts(buffer, "\\\\");
            break;
        case '\b':
            webxui_buffer_puts(buffer, "\\b");
            break;
        case '\f':
            webxui_buffer_puts(buffer, "\\f");
            break;
        case '\n':
            webxui_buffer_puts(buffer, "\\n");
            break;
        case '\r':
            webxui_buffer_puts(buffer, "\\r");
            break;
        case '\t':
            webxui_buffer_puts(buffer, "\\t");
            break;
        default:
            if (ch < 0x20) {
                char hex[7];
                snprintf(hex, sizeof hex, "\\u%04x", ch);
                webxui_buffer_puts(buffer, hex);
            } else {
                webxui_buffer_putc(buffer, (char)ch);
            }
            break;
        }
    }
    webxui_buffer_putc(buffer, '"');
}

static void webxui_write_value(webxui_buffer *buffer, const webxui_json *value) {
    if (value == NULL || value->type == WEBXUI_JSON_NULL) {
        webxui_buffer_puts(buffer, "null");
        return;
    }
    switch (value->type) {
    case WEBXUI_JSON_BOOL:
        webxui_buffer_puts(buffer, value->as.boolean ? "true" : "false");
        break;
    case WEBXUI_JSON_NUMBER:
        webxui_buffer_putn(buffer, value->as.literal.text, value->as.literal.len);
        break;
    case WEBXUI_JSON_STRING:
        webxui_write_escaped(buffer, value->as.literal.text, value->as.literal.len);
        break;
    case WEBXUI_JSON_ARRAY:
        webxui_buffer_putc(buffer, '[');
        for (size_t i = 0; i < value->as.array.len; i++) {
            if (i > 0) {
                webxui_buffer_putc(buffer, ',');
            }
            webxui_write_value(buffer, value->as.array.items[i]);
        }
        webxui_buffer_putc(buffer, ']');
        break;
    case WEBXUI_JSON_OBJECT: {
        webxui_buffer_putc(buffer, '{');
        int first = 1;
        for (webxui_json_member *member = value->as.object.head; member != NULL;
             member = member->next) {
            if (!first) {
                webxui_buffer_putc(buffer, ',');
            }
            first = 0;
            webxui_write_escaped(buffer, member->key, member->key_len);
            webxui_buffer_putc(buffer, ':');
            webxui_write_value(buffer, member->value);
        }
        webxui_buffer_putc(buffer, '}');
        break;
    }
    default:
        webxui_buffer_puts(buffer, "null");
        break;
    }
}

static char *webxui_json_text_serialize(const webxui_json *value, size_t *out_len) {
    webxui_buffer buffer;
    webxui_buffer_init(&buffer);
    webxui_write_value(&buffer, value);
    webxui_buffer_putc(&buffer, '\0');
    if (out_len != NULL) {
        *out_len = buffer.len - 1;
    }
    return buffer.data;
}

/* --- JSON Pointer / merge patch ---------------------------------------- */

typedef struct {
    char **items;
    size_t count;
} webxui_tokens;

static void webxui_tokens_free(webxui_tokens *tokens) {
    if (tokens->items != NULL) {
        for (size_t i = 0; i < tokens->count; i++) {
            free(tokens->items[i]);
        }
        free(tokens->items);
    }
    tokens->items = NULL;
    tokens->count = 0;
}

static int webxui_tokens_decode(const char *path, webxui_tokens *out) {
    out->items = NULL;
    out->count = 0;
    if (path == NULL || path[0] != '/') {
        return 0;
    }
    size_t count = 1;
    for (const char *p = path + 1; *p != '\0'; p++) {
        if (*p == '/') {
            count++;
        }
    }
    out->items = (char **)calloc(count, sizeof(char *));
    if (out->items == NULL) {
        abort();
    }
    out->count = count;
    const char *p = path + 1;
    for (size_t index = 0; index < count; index++) {
        const char *slash = strchr(p, '/');
        size_t len = slash == NULL ? strlen(p) : (size_t)(slash - p);
        char *token = (char *)webxui_alloc(len + 1);
        size_t j = 0;
        for (size_t i = 0; i < len; i++) {
            if (p[i] == '~' && i + 1 < len && (p[i + 1] == '1' || p[i + 1] == '0')) {
                token[j++] = p[i + 1] == '1' ? '/' : '~';
                i++;
            } else {
                token[j++] = p[i];
            }
        }
        token[j] = '\0';
        out->items[index] = token;
        if (slash == NULL) {
            break;
        }
        p = slash + 1;
    }
    return 1;
}

static int webxui_token_index(const char *token, size_t *out) {
    if (token == NULL || token[0] == '\0') {
        return 0;
    }
    size_t value = 0;
    for (const char *p = token; *p != '\0'; p++) {
        if (!isdigit((unsigned char)*p)) {
            return 0;
        }
        value = value * 10 + (size_t)(*p - '0');
    }
    *out = value;
    return 1;
}

static webxui_json *webxui_pointer_get(webxui_json *root, const webxui_tokens *tokens) {
    if (root == NULL) {
        return NULL;
    }
    webxui_json *current = root;
    for (size_t i = 0; i < tokens->count; i++) {
        if (current == NULL) {
            return NULL;
        }
        const char *token = tokens->items[i];
        if (current->type == WEBXUI_JSON_OBJECT) {
            webxui_json_member *member = webxui_object_member(current, token);
            if (member == NULL) {
                return NULL;
            }
            current = member->value;
        } else if (current->type == WEBXUI_JSON_ARRAY) {
            size_t index = 0;
            if (!webxui_token_index(token, &index) || index >= current->as.array.len) {
                return NULL;
            }
            current = current->as.array.items[index];
        } else {
            return NULL;
        }
    }
    return current;
}

static webxui_json *webxui_new_container(int array) {
    return webxui_json_new(array ? WEBXUI_JSON_ARRAY : WEBXUI_JSON_OBJECT);
}

static void webxui_array_extend(webxui_json *array, size_t index) {
    while (array->as.array.len <= index) {
        webxui_array_append(array, webxui_json_null());
    }
}

static int webxui_pointer_set(webxui_json **root, const webxui_tokens *tokens,
                              webxui_json *value) {
    if (*root == NULL || ((*root)->type != WEBXUI_JSON_OBJECT && (*root)->type != WEBXUI_JSON_ARRAY)) {
        webxui_json_free(*root);
        *root = webxui_json_new(WEBXUI_JSON_OBJECT);
    }
    webxui_json *current = *root;
    for (size_t i = 0; i + 1 < tokens->count; i++) {
        const char *token = tokens->items[i];
        int next_is_index = webxui_token_index(tokens->items[i + 1], &(size_t){0});
        if (current->type == WEBXUI_JSON_ARRAY) {
            size_t slot = 0;
            if (!webxui_token_index(token, &slot)) {
                webxui_json_free(value);
                return 0;
            }
            webxui_array_extend(current, slot);
            webxui_json *child = current->as.array.items[slot];
            if (child == NULL ||
                (child->type != WEBXUI_JSON_OBJECT && child->type != WEBXUI_JSON_ARRAY)) {
                webxui_json_free(child);
                child = webxui_new_container(next_is_index);
                current->as.array.items[slot] = child;
            }
            current = child;
        } else if (current->type == WEBXUI_JSON_OBJECT) {
            webxui_json *child = webxui_object_get(current, token);
            if (child == NULL ||
                (child->type != WEBXUI_JSON_OBJECT && child->type != WEBXUI_JSON_ARRAY)) {
                webxui_json *replacement = webxui_new_container(next_is_index);
                webxui_object_set(current, token, replacement);
                child = replacement;
            }
            current = child;
        } else {
            webxui_json_free(value);
            return 0;
        }
    }
    const char *last = tokens->items[tokens->count - 1];
    if (current->type == WEBXUI_JSON_ARRAY) {
        size_t slot = 0;
        if (!webxui_token_index(last, &slot)) {
            webxui_json_free(value);
            return 0;
        }
        webxui_array_extend(current, slot);
        webxui_json_free(current->as.array.items[slot]);
        current->as.array.items[slot] = value;
        return 1;
    }
    if (current->type == WEBXUI_JSON_OBJECT) {
        webxui_object_set(current, last, value);
        return 1;
    }
    webxui_json_free(value);
    return 0;
}

static webxui_json *webxui_merge_patch(webxui_json *base, const webxui_json *patch) {
    if (patch == NULL) {
        webxui_json_free(base);
        return webxui_json_null();
    }
    if (patch->type != WEBXUI_JSON_OBJECT) {
        webxui_json_free(base);
        return webxui_json_clone(patch);
    }
    if (base == NULL || base->type != WEBXUI_JSON_OBJECT) {
        webxui_json_free(base);
        base = webxui_json_new(WEBXUI_JSON_OBJECT);
    }
    for (webxui_json_member *member = patch->as.object.head; member != NULL;
         member = member->next) {
        if (member->value == NULL || member->value->type == WEBXUI_JSON_NULL) {
            webxui_json_member *existing = webxui_object_member(base, member->key);
            if (existing != NULL) {
                char *key = webxui_strndup(member->key, member->key_len);
                webxui_object_remove(base, key);
                free(key);
            }
            continue;
        }
        webxui_json_member *existing = webxui_object_member(base, member->key);
        if (member->value->type == WEBXUI_JSON_OBJECT) {
            webxui_json *merged = webxui_merge_patch(
                existing == NULL ? NULL : existing->value, member->value);
            if (existing != NULL) {
                existing->value = merged;
            } else {
                webxui_object_set_n(base, member->key, member->key_len, merged);
            }
        } else {
            webxui_json *clone = webxui_json_clone(member->value);
            webxui_object_set_n(base, member->key, member->key_len, clone);
        }
    }
    return base;
}

/* --- state / ping / bootstrap ------------------------------------------ */

static int webxui_make_dir(const char *path) {
    if (path == NULL || path[0] == '\0') {
        return 0;
    }
    if (svcd_mkdir(path) == 0) {
        return 1;
    }
    return errno == EEXIST ? 1 : 0;
}

static int webxui_state_path(char *out, size_t size) {
    if (webxui_data_dir[0] == '\0') {
        return 0;
    }
    int written = snprintf(out, size, "%s/state/state.json", webxui_data_dir);
    return written > 0 && (size_t)written < size;
}

static int webxui_make_state_dirs(void) {
    if (webxui_data_dir[0] == '\0') {
        return 0;
    }
    if (!webxui_make_dir(webxui_data_dir)) {
        return 0;
    }
    char dir[600];
    int written = snprintf(dir, sizeof dir, "%s/state", webxui_data_dir);
    if (written <= 0 || (size_t)written >= sizeof dir) {
        return 0;
    }
    return webxui_make_dir(dir);
}

static webxui_json *webxui_read_state(const char *path) {
    size_t size = 0;
    char *text = svcd_read_file(path, &size);
    if (text == NULL) {
        return NULL;
    }
    webxui_json *value = webxui_parse_json(text, size);
    free(text);
    return value;
}

static int webxui_write_state(const char *path, const webxui_json *value) {
    if (!webxui_make_state_dirs()) {
        return 0;
    }
    size_t len = 0;
    char *text = webxui_json_text_serialize(value, &len);
    char temp[700];
    static unsigned long seq = 0;
    seq++;
    int written = snprintf(temp, sizeof temp, "%s.tmp-%lu", path, seq);
    if (written <= 0 || (size_t)written >= sizeof temp) {
        free(text);
        return 0;
    }
    FILE *file = fopen(temp, "wb");
    if (file == NULL) {
        free(text);
        return 0;
    }
    size_t stored = fwrite(text, 1, len, file);
    fclose(file);
    free(text);
    if (stored != len) {
        remove(temp);
        return 0;
    }
#ifdef _WIN32
    remove(path);
#endif
    if (rename(temp, path) != 0) {
        remove(temp);
        return 0;
    }
    return 1;
}

static svcd_outcome webxui_outcome_json(webxui_json *value) {
    size_t len = 0;
    char *text = webxui_json_text_serialize(value, &len);
    webxui_json_free(value);
    svcd_outcome outcome = svcd_text(text);
    free(text);
    return outcome;
}

static svcd_outcome webxui_state_call(webxui_json *args) {
    char path[600];
    if (!webxui_state_path(path, sizeof path)) {
        return svcd_error("state 需要插件 data 目录");
    }
    const webxui_json *op_value = webxui_object_get(args, "op");
    const char *op = op_value != NULL && op_value->type == WEBXUI_JSON_STRING
                         ? op_value->as.literal.text
                         : "";
    if (strcmp(op, "load") == 0) {
        webxui_json *state = webxui_read_state(path);
        webxui_json *result = webxui_json_new(WEBXUI_JSON_OBJECT);
        webxui_object_set(result, "ok", webxui_json_bool(1));
        webxui_object_set(result, "state", state == NULL ? webxui_json_null() : state);
        return webxui_outcome_json(result);
    }
    if (strcmp(op, "save") == 0) {
        webxui_json *state = webxui_object_get(args, "state");
        if (state == NULL) {
            return svcd_error("state 的 save 需要 state");
        }
        int persisted = webxui_write_state(path, state);
        webxui_json *result = webxui_json_new(WEBXUI_JSON_OBJECT);
        webxui_object_set(result, "ok", webxui_json_bool(1));
        webxui_object_set(result, "persisted", webxui_json_bool(persisted));
        webxui_object_set(result, "state", webxui_json_clone(state));
        return webxui_outcome_json(result);
    }
    if (strcmp(op, "delete") == 0) {
        remove(path);
        webxui_json *result = webxui_json_new(WEBXUI_JSON_OBJECT);
        webxui_object_set(result, "ok", webxui_json_bool(1));
        return webxui_outcome_json(result);
    }
    if (strcmp(op, "get") == 0) {
        webxui_json *path_value = webxui_object_get(args, "path");
        if (path_value == NULL || path_value->type != WEBXUI_JSON_STRING) {
            return svcd_error("state 的 get 需要 path");
        }
        webxui_tokens tokens;
        if (!webxui_tokens_decode(path_value->as.literal.text, &tokens)) {
            return svcd_error("path 必须是以 / 开头的 JSON Pointer");
        }
        webxui_json *state = webxui_read_state(path);
        webxui_json *value = webxui_pointer_get(state, &tokens);
        webxui_json *result = webxui_json_new(WEBXUI_JSON_OBJECT);
        webxui_object_set(result, "ok", webxui_json_bool(1));
        webxui_object_set(result, "value",
                          value == NULL ? webxui_json_null() : webxui_json_clone(value));
        webxui_tokens_free(&tokens);
        webxui_json_free(state);
        return webxui_outcome_json(result);
    }
    if (strcmp(op, "set") == 0) {
        webxui_json *path_value = webxui_object_get(args, "path");
        webxui_json *value = webxui_object_get(args, "value");
        if (path_value == NULL || path_value->type != WEBXUI_JSON_STRING) {
            return svcd_error("state 的 set 需要 path");
        }
        if (value == NULL) {
            return svcd_error("state 的 set 需要 value");
        }
        webxui_tokens tokens;
        if (!webxui_tokens_decode(path_value->as.literal.text, &tokens)) {
            return svcd_error("path 必须是以 / 开头的 JSON Pointer");
        }
        webxui_json *state = webxui_read_state(path);
        if (!webxui_pointer_set(&state, &tokens, webxui_json_clone(value))) {
            webxui_tokens_free(&tokens);
            webxui_json_free(state);
            return svcd_error("无法写入目标路径");
        }
        webxui_tokens_free(&tokens);
        int persisted = webxui_write_state(path, state);
        webxui_json *result = webxui_json_new(WEBXUI_JSON_OBJECT);
        webxui_object_set(result, "ok", webxui_json_bool(1));
        webxui_object_set(result, "persisted", webxui_json_bool(persisted));
        webxui_object_set(result, "state", state);
        return webxui_outcome_json(result);
    }
    if (strcmp(op, "patch") == 0) {
        webxui_json *patch = webxui_object_get(args, "patch");
        if (patch == NULL) {
            return svcd_error("state 的 patch 需要 patch");
        }
        webxui_json *state = webxui_read_state(path);
        state = webxui_merge_patch(state, patch);
        int persisted = webxui_write_state(path, state);
        webxui_json *result = webxui_json_new(WEBXUI_JSON_OBJECT);
        webxui_object_set(result, "ok", webxui_json_bool(1));
        webxui_object_set(result, "persisted", webxui_json_bool(persisted));
        webxui_object_set(result, "state", state);
        return webxui_outcome_json(result);
    }
    char message[192];
    snprintf(message, sizeof message, "state 不支持 op：%s", op);
    return svcd_error(message);
}

static svcd_outcome webxui_ping_call(webxui_json *args) {
    const webxui_json *message = webxui_object_get(args, "message");
    const char *text = "pong";
    if (message != NULL && message->type == WEBXUI_JSON_STRING) {
        text = message->as.literal.text;
    }
    webxui_json *result = webxui_json_new(WEBXUI_JSON_OBJECT);
    webxui_object_set(result, "ok", webxui_json_bool(1));
    webxui_object_set(result, "message", webxui_json_string(text));
    return webxui_outcome_json(result);
}

static svcd_outcome webxui_bootstrap_call(webxui_json *args) {
    webxui_json *database = webxui_object_get(args, "database");
    webxui_json *migrations = webxui_object_get(args, "migrations");
    if (database == NULL || database->type != WEBXUI_JSON_STRING ||
        database->as.literal.len == 0) {
        return svcd_error("bootstrap 需要 database");
    }
    if (migrations == NULL || migrations->type != WEBXUI_JSON_ARRAY) {
        return svcd_error("bootstrap 需要 migrations 数组");
    }
    webxui_json *inner = webxui_json_new(WEBXUI_JSON_OBJECT);
    webxui_object_set(inner, "database",
                      webxui_json_text(WEBXUI_JSON_STRING, database->as.literal.text,
                                       database->as.literal.len));
    webxui_object_set(inner, "migrations", webxui_json_clone(migrations));
    size_t len = 0;
    char *text = webxui_json_text_serialize(inner, &len);
    webxui_json_free(inner);
    int queued = svcd_peer_queue("turso", "migrate", text);
    free(text);
    if (!queued) {
        return svcd_error("bootstrap 需要宿主 Peer 票据");
    }
    webxui_json *result = webxui_json_new(WEBXUI_JSON_OBJECT);
    webxui_object_set(result, "queued", webxui_json_bool(1));
    return webxui_outcome_json(result);
}

static void webxui_app_init(svcd_context *context) {
    if (context == NULL) {
        webxui_data_dir[0] = '\0';
        return;
    }
    snprintf(webxui_data_dir, sizeof webxui_data_dir, "%s", context->data_dir);
}

static int webxui_app_is_builtin(const char *name) {
    return name != NULL &&
           (strcmp(name, "ping") == 0 || strcmp(name, "state") == 0 ||
            strcmp(name, "bootstrap") == 0);
}

static svcd_outcome webxui_app_handle(const char *name, const char *args_json, void *user) {
    (void)user;
    const char *text = args_json == NULL ? "{}" : args_json;
    webxui_json *args = webxui_parse_json(text, strlen(text));
    if (args == NULL || args->type != WEBXUI_JSON_OBJECT) {
        webxui_json_free(args);
        return svcd_error("arguments 必须是 JSON 对象");
    }
    svcd_outcome outcome;
    if (strcmp(name, "ping") == 0) {
        outcome = webxui_ping_call(args);
    } else if (strcmp(name, "state") == 0) {
        outcome = webxui_state_call(args);
    } else if (strcmp(name, "bootstrap") == 0) {
        outcome = webxui_bootstrap_call(args);
    } else {
        outcome = svcd_error("unknown tool");
    }
    webxui_json_free(args);
    return outcome;
}

#endif /* WEBXUI_APP_RUNTIME_H */
