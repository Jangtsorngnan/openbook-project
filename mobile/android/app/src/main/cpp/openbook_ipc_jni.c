#include <jni.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>

extern char *ob_ipc_start(const char *root);
extern char *ob_ipc_start_catalog(const char *root);
extern char *ob_ipc_mutation(const uint8_t *data, size_t len);
extern char *ob_ipc_request(const uint8_t *data, size_t len);
extern bool ob_ipc_health(void);
extern bool ob_ipc_stop(void);
extern void ob_ipc_string_free(char *s);

static jbyteArray result(JNIEnv *env, char *response) {
    if (!response) return NULL;
    size_t length = strlen(response);
    jbyteArray out = NULL;
    if (length <= 6 * 1024 * 1024) {
        out = (*env)->NewByteArray(env, (jsize)length);
        if (out) (*env)->SetByteArrayRegion(env, out, 0, (jsize)length,
                                          (const jbyte *)response);
    }
    ob_ipc_string_free(response);
    return out;
}

JNIEXPORT jbyteArray JNICALL
Java_dev_openbook_openbook_1mobile_IpcNative_startCore(JNIEnv *env, jobject thiz,
                                                        jbyteArray bytes, jboolean catalog) {
    if (!bytes) return NULL;
    jsize n = (*env)->GetArrayLength(env, bytes);
    if (n <= 0 || n > 4096) return NULL;
    char *root = malloc((size_t)n + 1);
    if (!root) return NULL;
    (*env)->GetByteArrayRegion(env, bytes, 0, n, (jbyte *)root);
    if ((*env)->ExceptionCheck(env) || memchr(root, 0, (size_t)n)) {
        free(root);
        return NULL;
    }
    root[n] = 0;
    char *response = catalog ? ob_ipc_start_catalog(root) : ob_ipc_start(root);
    free(root);
    return result(env, response);
}

JNIEXPORT jbyteArray JNICALL
Java_dev_openbook_openbook_1mobile_IpcNative_requestCore(JNIEnv *env, jobject thiz,
                                                          jbyteArray bytes, jboolean mutation) {
    if (!bytes) return NULL;
    jsize n = (*env)->GetArrayLength(env, bytes);
    if (n <= 0 || n > 1024 * 1024) return NULL;
    jbyte *data = (*env)->GetByteArrayElements(env, bytes, NULL);
    if (!data) return NULL;
    char *response = mutation ? ob_ipc_mutation((const uint8_t *)data, (size_t)n)
                              : ob_ipc_request((const uint8_t *)data, (size_t)n);
    (*env)->ReleaseByteArrayElements(env, bytes, data, JNI_ABORT);
    return result(env, response);
}

JNIEXPORT jboolean JNICALL
Java_dev_openbook_openbook_1mobile_IpcNative_healthCore(JNIEnv *env, jobject thiz) {
    return ob_ipc_health() ? JNI_TRUE : JNI_FALSE;
}

JNIEXPORT jboolean JNICALL
Java_dev_openbook_openbook_1mobile_IpcNative_stopCore(JNIEnv *env, jobject thiz) {
    return ob_ipc_stop() ? JNI_TRUE : JNI_FALSE;
}
