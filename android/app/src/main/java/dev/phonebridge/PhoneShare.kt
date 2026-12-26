package dev.phonebridge

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.DocumentsContract
import org.json.JSONArray
import org.json.JSONObject
import java.io.IOException

/**
 * Lets the PC browse and pull files ONLY from folders the user explicitly picked via Android's
 * Storage Access Framework (`ACTION_OPEN_DOCUMENT_TREE`). Zero All Files Access needed.
 */
object PhoneShare {
    private const val PREF_KEY = "pfs_trees"

    fun listTrees(c: Context): List<Pair<String, String>> {
        val raw = c.getSharedPreferences("pb", Context.MODE_PRIVATE).getString(PREF_KEY, null) ?: return emptyList()
        val arr = runCatching { JSONArray(raw) }.getOrDefault(JSONArray())
        return (0 until arr.length()).mapNotNull { i ->
            val o = arr.optJSONObject(i) ?: return@mapNotNull null
            val u = o.optString("uri")
            val n = o.optString("name")
            if (u.isEmpty()) null else u to n.ifEmpty { "Folder" }
        }
    }

    fun addTree(c: Context, uri: Uri): String {
        runCatching {
            c.contentResolver.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
        val docId = DocumentsContract.getTreeDocumentId(uri)
        val pretty = docId.substringAfter(':', docId).substringAfterLast('/').ifEmpty { "Shared folder" }
        val existing = listTrees(c).toMutableList()
        val s = uri.toString()
        if (existing.none { it.first == s }) {
            existing.add(s to pretty)
            saveTrees(c, existing)
        }
        return pretty
    }

    fun removeTree(c: Context, uriStr: String) {
        val existing = listTrees(c).filterNot { it.first == uriStr }
        saveTrees(c, existing)
        runCatching {
            c.contentResolver.releasePersistableUriPermission(Uri.parse(uriStr), Intent.FLAG_GRANT_READ_URI_PERMISSION)
        }
    }

    private fun saveTrees(c: Context, list: List<Pair<String, String>>) {
        val arr = JSONArray()
        list.forEach { (u, n) -> arr.put(JSONObject().put("uri", u).put("name", n)) }
        c.getSharedPreferences("pb", Context.MODE_PRIVATE).edit().putString(PREF_KEY, arr.toString()).apply()
    }

    fun rootsJson(c: Context): String {
        val arr = JSONArray()
        listTrees(c).forEach { (u, n) ->
            val treeUri = Uri.parse(u)
            val rootDoc = runCatching { DocumentsContract.getTreeDocumentId(treeUri) }.getOrNull() ?: return@forEach
            arr.put(JSONObject().put("name", n).put("tree", u).put("id", rootDoc).put("dir", true))
        }
        return arr.toString()
    }

    fun listJson(c: Context, treeStr: String, docId: String): String {
        if (listTrees(c).none { it.first == treeStr }) throw SecurityException("Folder is not shared")
        val treeUri = Uri.parse(treeStr)
        val parentDoc = docId.ifBlank { DocumentsContract.getTreeDocumentId(treeUri) }
        val childUri = DocumentsContract.buildChildDocumentsUriUsingTree(treeUri, parentDoc)
        val cols = arrayOf(
            DocumentsContract.Document.COLUMN_DOCUMENT_ID,
            DocumentsContract.Document.COLUMN_DISPLAY_NAME,
            DocumentsContract.Document.COLUMN_MIME_TYPE,
            DocumentsContract.Document.COLUMN_SIZE,
            DocumentsContract.Document.COLUMN_LAST_MODIFIED,
        )
        val items = mutableListOf<JSONObject>()
        c.contentResolver.query(childUri, cols, null, null, null)?.use { cur ->
            while (cur.moveToNext()) {
                val id = cur.getString(0) ?: continue
                val name = cur.getString(1) ?: "item"
                val mime = cur.getString(2) ?: ""
                val isDir = mime == DocumentsContract.Document.MIME_TYPE_DIR
                items.add(
                    JSONObject()
                        .put("id", id)
                        .put("tree", treeStr)
                        .put("name", name)
                        .put("dir", isDir)
                        .put("size", if (isDir) 0L else cur.getLong(3))
                        .put("modified", cur.getLong(4))
                )
            }
        }
        items.sortWith(compareByDescending<JSONObject> { it.getBoolean("dir") }.thenBy { it.getString("name").lowercase() })
        return JSONArray(items).toString()
    }

    fun uploadFile(c: Context, api: Api, host: String, reqId: String, treeStr: String, docId: String, name: String, endpoint: String = "/pfs/file") {
        if (listTrees(c).none { it.first == treeStr }) throw SecurityException("Folder is not shared")
        val treeUri = Uri.parse(treeStr)
        val docUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, docId)
        val conn = api.upload(host, "$endpoint?id=" + enc(reqId) + "&name=" + enc(name))
        conn.setRequestProperty("Content-Type", "application/octet-stream")
        try {
            val ins = c.contentResolver.openInputStream(docUri) ?: throw IOException("Could not open file")
            ins.use { i -> conn.outputStream.use { o -> i.copyTo(o, 128 * 1024) } }
            val code = conn.responseCode
            if (code !in 200..299) throw IOException("PC answered HTTP $code")
        } finally {
            conn.disconnect()
        }
    }

    fun handleCommand(c: Context, api: Api, host: String, line: String) {
        val parts = line.removePrefix("pfs ").split('\t')
        val reqId = parts.getOrNull(0) ?: return
        val op = parts.getOrNull(1) ?: return
        Thread {
            runCatching {
                when (op) {
                    "roots" -> api.post(host, "/pfs/reply?id=" + enc(reqId), rootsJson(c))
                    "list" -> {
                        val tree = parts.getOrNull(2) ?: throw IOException("Missing folder")
                        val doc = parts.getOrNull(3) ?: ""
                        api.post(host, "/pfs/reply?id=" + enc(reqId), listJson(c, tree, doc))
                    }
                    "get" -> {
                        val tree = parts.getOrNull(2) ?: throw IOException("Missing folder")
                        val doc = parts.getOrNull(3) ?: throw IOException("Missing file")
                        val name = parts.getOrNull(4) ?: "file"
                        uploadFile(c, api, host, reqId, tree, doc, name, "/pfs/file")
                    }
                    "raw" -> {
                        val tree = parts.getOrNull(2) ?: throw IOException("Missing folder")
                        val doc = parts.getOrNull(3) ?: throw IOException("Missing file")
                        val name = parts.getOrNull(4) ?: "file"
                        uploadFile(c, api, host, reqId, tree, doc, name, "/pfs/raw")
                    }
                }
            }.onFailure { e ->
                runCatching { api.post(host, "/pfs/error?id=" + enc(reqId), e.message ?: "Failed") }
            }
        }.start()
    }
}
