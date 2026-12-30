package dev.phonebridge

import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Point
import android.media.MediaMetadataRetriever
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.provider.DocumentsContract
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.IOException

/**
 * Lets the paired PC browse, preview, and (when granted Editor access) upload, edit, rename, create
 * folders, and delete files on the phone.
 *
 * Supports two opt-in sharing modes with Google Drive-style permissions (`viewer` = read-only,
 * `editor` = read & write), enforced strictly on the phone:
 *  - Per-folder Storage Access Framework trees (`content://...`), default `viewer`
 *  - Optional All Files Access (`all://internal`) backed by MANAGE_EXTERNAL_STORAGE (off by default)
 */
object PhoneShare {
    const val ALL_TREE = "all://internal"
    private const val PREF_KEY = "pfs_trees"
    private const val PREF_ALL_MODE = "pfs_all_mode"
    private val pool = java.util.concurrent.Executors.newFixedThreadPool(4)

    data class SharedTree(val uri: String, val name: String, val mode: String)

    fun hasAllFilesPermission(): Boolean =
        if (Build.VERSION.SDK_INT >= 30) Environment.isExternalStorageManager() else false

    fun allMode(c: Context): String =
        c.getSharedPreferences("pb", Context.MODE_PRIVATE).getString(PREF_ALL_MODE, "off") ?: "off"

    fun setAllMode(c: Context, mode: String) {
        val m = when (mode) {
            "viewer", "editor" -> mode
            else -> "off"
        }
        c.getSharedPreferences("pb", Context.MODE_PRIVATE).edit().putString(PREF_ALL_MODE, m).apply()
    }

    /** Effective All Files mode: only active when the user both enabled it AND granted Android's permission. */
    fun effectiveAllMode(c: Context): String {
        val m = allMode(c)
        return if (m != "off" && hasAllFilesPermission()) m else "off"
    }

    fun listTrees(c: Context): List<SharedTree> {
        val raw = c.getSharedPreferences("pb", Context.MODE_PRIVATE).getString(PREF_KEY, null) ?: return emptyList()
        val arr = runCatching { JSONArray(raw) }.getOrDefault(JSONArray())
        return (0 until arr.length()).mapNotNull { i ->
            val o = arr.optJSONObject(i) ?: return@mapNotNull null
            val u = o.optString("uri")
            val n = o.optString("name")
            val m = if (o.optString("mode") == "editor") "editor" else "viewer"
            if (u.isEmpty()) null else SharedTree(u, n.ifEmpty { "Folder" }, m)
        }
    }

    fun hasWriteGrant(c: Context, uriStr: String): Boolean =
        c.contentResolver.persistedUriPermissions.any { it.uri.toString() == uriStr && it.isWritePermission }

    fun addTree(c: Context, uri: Uri, mode: String = "viewer"): Pair<String, String> {
        val wantWrite = mode == "editor"
        var flags = Intent.FLAG_GRANT_READ_URI_PERMISSION
        if (wantWrite) flags = flags or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
        runCatching { c.contentResolver.takePersistableUriPermission(uri, flags) }
        val actualMode = if (wantWrite && hasWriteGrant(c, uri.toString())) "editor" else "viewer"
        val docId = DocumentsContract.getTreeDocumentId(uri)
        val pretty = docId.substringAfter(':', docId).substringAfterLast('/').ifEmpty { "Shared folder" }
        val existing = listTrees(c).toMutableList()
        val s = uri.toString()
        val idx = existing.indexOfFirst { it.uri == s }
        if (idx >= 0) {
            existing[idx] = SharedTree(s, pretty, actualMode)
        } else {
            existing.add(SharedTree(s, pretty, actualMode))
        }
        saveTrees(c, existing)
        return pretty to actualMode
    }

    /** Changes a shared SAF folder between Viewer and Editor. Returns false if Android still needs a write grant. */
    fun setTreeMode(c: Context, uriStr: String, mode: String): Boolean {
        val clean = if (mode == "editor") "editor" else "viewer"
        if (clean == "editor" && !hasWriteGrant(c, uriStr)) {
            val got = runCatching {
                c.contentResolver.takePersistableUriPermission(
                    Uri.parse(uriStr),
                    Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
                )
            }.isSuccess && hasWriteGrant(c, uriStr)
            if (!got) return false
        }
        val updated = listTrees(c).map { if (it.uri == uriStr) it.copy(mode = clean) else it }
        saveTrees(c, updated)
        return true
    }

    fun removeTree(c: Context, uriStr: String) {
        val existing = listTrees(c).filterNot { it.uri == uriStr }
        saveTrees(c, existing)
        runCatching {
            c.contentResolver.releasePersistableUriPermission(
                Uri.parse(uriStr),
                Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
            )
        }
    }

    private fun saveTrees(c: Context, list: List<SharedTree>) {
        val arr = JSONArray()
        list.forEach { t ->
            arr.put(JSONObject().put("uri", t.uri).put("name", t.name).put("mode", t.mode))
        }
        c.getSharedPreferences("pb", Context.MODE_PRIVATE).edit().putString(PREF_KEY, arr.toString()).apply()
    }

    /** Returns the active mode ("viewer" | "editor") for a tree, or throws SecurityException if not shared. */
    private fun modeFor(c: Context, treeStr: String): String {
        if (treeStr == ALL_TREE) {
            val m = effectiveAllMode(c)
            if (m == "off") throw SecurityException("All files access is turned off on the phone")
            return m
        }
        val t = listTrees(c).firstOrNull { it.uri == treeStr } ?: throw SecurityException("Folder is not shared")
        return t.mode
    }

    private fun requireEditor(c: Context, treeStr: String) {
        if (modeFor(c, treeStr) != "editor") {
            throw SecurityException("Read-only (Viewer) access — switch to Editor on the phone to make changes")
        }
    }

    private fun sanitizeName(raw: String): String {
        val base = raw.trim().replace(Regex("[/\\\\:*?\"<>|\\p{Cntrl}]"), "_")
        if (base.isEmpty() || base == "." || base == "..") throw IOException("Invalid name")
        return base.take(180)
    }

    private fun allRoot(): File = Environment.getExternalStorageDirectory().canonicalFile

    /** Resolves a relative path inside internal storage safely (blocks any `..` escape). */
    private fun resolveAllFile(rel: String): File {
        val root = allRoot()
        val clean = rel.trim().trimStart('/', '\\')
        val candidate = if (clean.isEmpty()) root else File(root, clean)
        val canon = candidate.canonicalFile
        val rootPath = root.path
        if (canon.path != rootPath && !canon.path.startsWith(rootPath + File.separator)) {
            throw SecurityException("Path outside shared storage")
        }
        return canon
    }

    private fun relOf(file: File): String {
        val rootPath = allRoot().path
        val canon = file.canonicalPath
        return if (canon == rootPath) "" else canon.removePrefix(rootPath + File.separator).replace(File.separatorChar, '/')
    }

    private fun freeChildFile(dir: File, name: String): File {
        var f = File(dir, name)
        if (!f.exists()) return f
        val dot = name.lastIndexOf('.')
        val (stem, ext) = if (dot > 0) name.substring(0, dot) to name.substring(dot) else name to ""
        for (i in 1..999) {
            f = File(dir, "$stem ($i)$ext")
            if (!f.exists()) return f
        }
        return File(dir, "${System.currentTimeMillis()}-$name")
    }

    fun rootsJson(c: Context): String {
        val arr = JSONArray()
        val am = effectiveAllMode(c)
        if (am != "off") {
            arr.put(
                JSONObject()
                    .put("name", "Internal storage")
                    .put("tree", ALL_TREE)
                    .put("id", "")
                    .put("dir", true)
                    .put("mode", am)
                    .put("kind", "all")
            )
        }
        listTrees(c).forEach { t ->
            val treeUri = Uri.parse(t.uri)
            val rootDoc = runCatching { DocumentsContract.getTreeDocumentId(treeUri) }.getOrNull() ?: return@forEach
            arr.put(
                JSONObject()
                    .put("name", t.name)
                    .put("tree", t.uri)
                    .put("id", rootDoc)
                    .put("dir", true)
                    .put("mode", t.mode)
                    .put("kind", "saf")
            )
        }
        return arr.toString()
    }

    fun listJson(c: Context, treeStr: String, docId: String): String {
        val mode = modeFor(c, treeStr)
        val items = mutableListOf<JSONObject>()
        if (treeStr == ALL_TREE) {
            val rootPath = allRoot().path
            val dir = resolveAllFile(docId)
            if (!dir.isDirectory) throw IOException("Folder not found")
            val children = dir.listFiles() ?: emptyArray()
            val dirRel = if (dir.path == rootPath) "" else dir.path.removePrefix(rootPath + File.separator).replace(File.separatorChar, '/')
            for (f in children) {
                val isDir = f.isDirectory
                val rel = if (dirRel.isEmpty()) f.name else "$dirRel/${f.name}"
                items.add(
                    JSONObject()
                        .put("id", rel)
                        .put("tree", ALL_TREE)
                        .put("name", f.name)
                        .put("dir", isDir)
                        .put("size", if (isDir) 0L else f.length())
                        .put("modified", f.lastModified())
                        .put("mode", mode)
                )
            }
        } else {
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
                            .put("mode", mode)
                    )
                }
            }
        }
        items.sortWith(compareByDescending<JSONObject> { it.getBoolean("dir") }.thenBy { it.getString("name").lowercase() })
        return JSONArray(items).toString()
    }

    fun uploadThumb(c: Context, api: Api, host: String, reqId: String, treeStr: String, docId: String, name: String) {
        modeFor(c, treeStr)
        val ext = name.substringAfterLast('.', "").lowercase()
        val isVideo = ext in setOf("mp4", "webm", "mov", "m4v", "mkv", "ogv", "3gp")
        val bmp: Bitmap? = if (treeStr == ALL_TREE) {
            val f = resolveAllFile(docId)
            if (isVideo) {
                runCatching {
                    val mmr = MediaMetadataRetriever()
                    try {
                        mmr.setDataSource(f.path)
                        mmr.getFrameAtTime(1_000_000L, MediaMetadataRetriever.OPTION_CLOSEST_SYNC) ?: mmr.frameAtTime
                    } finally {
                        mmr.release()
                    }
                }.getOrNull()
            } else {
                runCatching { decodeSampledFile(f) }.getOrNull()
            }
        } else {
            val treeUri = Uri.parse(treeStr)
            val docUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, docId)
            runCatching {
                DocumentsContract.getDocumentThumbnail(c.contentResolver, docUri, Point(320, 320), null)
            }.getOrNull() ?: run {
                if (isVideo) {
                    runCatching {
                        val mmr = MediaMetadataRetriever()
                        try {
                            mmr.setDataSource(c, docUri)
                            mmr.getFrameAtTime(1_000_000L, MediaMetadataRetriever.OPTION_CLOSEST_SYNC) ?: mmr.frameAtTime
                        } finally {
                            mmr.release()
                        }
                    }.getOrNull()
                } else {
                    runCatching { decodeSampledUri(c, docUri) }.getOrNull()
                }
            }
        }
        val safeBmp = bmp ?: throw IOException("No thumbnail")
        val maxSide = 320
        val w = safeBmp.width; val h = safeBmp.height
        val scaled = if (maxOf(w, h) > maxSide) {
            val scale = maxSide.toFloat() / maxOf(w, h)
            Bitmap.createScaledBitmap(safeBmp, maxOf(1, (w * scale).toInt()), maxOf(1, (h * scale).toInt()), true)
        } else safeBmp
        val baos = ByteArrayOutputStream()
        scaled.compress(Bitmap.CompressFormat.JPEG, 74, baos)
        if (scaled !== safeBmp) scaled.recycle()
        safeBmp.recycle()
        val bytes = baos.toByteArray()
        val conn = api.upload(host, "/pfs/thumb?id=" + enc(reqId))
        conn.setRequestProperty("Content-Type", "image/jpeg")
        try {
            conn.outputStream.use { it.write(bytes) }
            val code = conn.responseCode
            if (code !in 200..299) throw IOException("PC answered HTTP $code")
        } finally {
            conn.disconnect()
        }
    }

    private fun decodeSampledFile(f: File): Bitmap? {
        val opts = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeFile(f.path, opts)
        val maxDim = maxOf(opts.outWidth, opts.outHeight)
        var sample = 1
        while (maxDim / sample > 640) sample *= 2
        return BitmapFactory.decodeFile(f.path, BitmapFactory.Options().apply { inSampleSize = sample })
    }

    private fun decodeSampledUri(c: Context, docUri: Uri): Bitmap? {
        val opts = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        c.contentResolver.openInputStream(docUri)?.use { BitmapFactory.decodeStream(it, null, opts) }
        val maxDim = maxOf(opts.outWidth, opts.outHeight)
        var sample = 1
        while (maxDim / sample > 640) sample *= 2
        return c.contentResolver.openInputStream(docUri)?.use {
            BitmapFactory.decodeStream(it, null, BitmapFactory.Options().apply { inSampleSize = sample })
        }
    }

    fun uploadFile(c: Context, api: Api, host: String, reqId: String, treeStr: String, docId: String, name: String, endpoint: String = "/pfs/file") {
        modeFor(c, treeStr)
        val conn = api.upload(host, "$endpoint?id=" + enc(reqId) + "&name=" + enc(name))
        conn.setRequestProperty("Content-Type", "application/octet-stream")
        try {
            val ins = if (treeStr == ALL_TREE) {
                FileInputStream(resolveAllFile(docId))
            } else {
                val treeUri = Uri.parse(treeStr)
                val docUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, docId)
                c.contentResolver.openInputStream(docUri) ?: throw IOException("Could not open file")
            }
            ins.use { i -> conn.outputStream.use { o -> i.copyTo(o, 128 * 1024) } }
            val code = conn.responseCode
            if (code !in 200..299) throw IOException("PC answered HTTP $code")
        } finally {
            conn.disconnect()
        }
    }

    // ---------- Editor-only operations (enforced on phone) ----------

    fun putFile(c: Context, api: Api, host: String, reqId: String, treeStr: String, parentDoc: String, rawName: String, overwrite: Boolean): String {
        requireEditor(c, treeStr)
        val name = sanitizeName(rawName)
        val conn = api.conn(host, "/pfs/upload?id=" + enc(reqId), timeout = 10_000, read = 120_000)
        val mime = conn.contentType?.substringBefore(';')?.trim()?.ifEmpty { "application/octet-stream" } ?: "application/octet-stream"
        try {
            if (treeStr == ALL_TREE) {
                val dir = resolveAllFile(parentDoc)
                if (!dir.isDirectory) throw IOException("Parent folder not found")
                val target = if (overwrite) File(dir, name) else freeChildFile(dir, name)
                val part = File(dir, ".pb-upload-${System.currentTimeMillis()}.part")
                try {
                    conn.inputStream.use { i -> FileOutputStream(part).use { o -> i.copyTo(o, 128 * 1024) } }
                    if (target.exists() && overwrite) target.delete()
                    if (!part.renameTo(target)) {
                        part.copyTo(target, overwrite = true)
                        part.delete()
                    }
                } catch (e: Exception) {
                    part.delete()
                    throw e
                }
                return JSONObject().put("id", relOf(target)).put("name", target.name).put("size", target.length()).toString()
            } else {
                val treeUri = Uri.parse(treeStr)
                val pDoc = parentDoc.ifBlank { DocumentsContract.getTreeDocumentId(treeUri) }
                val parentUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, pDoc)
                val existingDoc = if (overwrite) findSafChild(c, treeUri, pDoc, name) else null
                val targetUri = existingDoc ?: DocumentsContract.createDocument(c.contentResolver, parentUri, mime, name)
                    ?: throw IOException("Could not create file in folder")
                try {
                    conn.inputStream.use { i ->
                        val out = c.contentResolver.openOutputStream(targetUri, "wt")
                            ?: throw IOException("Could not write to file")
                        out.use { o -> i.copyTo(o, 128 * 1024) }
                    }
                } catch (e: Exception) {
                    if (existingDoc == null) runCatching { DocumentsContract.deleteDocument(c.contentResolver, targetUri) }
                    throw e
                }
                val newId = DocumentsContract.getDocumentId(targetUri)
                return JSONObject().put("id", newId).put("name", name).toString()
            }
        } finally {
            conn.disconnect()
        }
    }

    private fun findSafChild(c: Context, treeUri: Uri, parentDoc: String, name: String): Uri? {
        val childUri = DocumentsContract.buildChildDocumentsUriUsingTree(treeUri, parentDoc)
        val cols = arrayOf(DocumentsContract.Document.COLUMN_DOCUMENT_ID, DocumentsContract.Document.COLUMN_DISPLAY_NAME)
        c.contentResolver.query(childUri, cols, null, null, null)?.use { cur ->
            while (cur.moveToNext()) {
                if (cur.getString(1) == name) {
                    return DocumentsContract.buildDocumentUriUsingTree(treeUri, cur.getString(0))
                }
            }
        }
        return null
    }

    fun mkdir(c: Context, treeStr: String, parentDoc: String, rawName: String): String {
        requireEditor(c, treeStr)
        val name = sanitizeName(rawName)
        if (treeStr == ALL_TREE) {
            val dir = resolveAllFile(parentDoc)
            if (!dir.isDirectory) throw IOException("Parent folder not found")
            val target = File(dir, name)
            if (!target.exists() && !target.mkdirs()) throw IOException("Could not create folder")
            return JSONObject().put("id", relOf(target)).put("name", target.name).toString()
        } else {
            val treeUri = Uri.parse(treeStr)
            val pDoc = parentDoc.ifBlank { DocumentsContract.getTreeDocumentId(treeUri) }
            val parentUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, pDoc)
            val created = DocumentsContract.createDocument(c.contentResolver, parentUri, DocumentsContract.Document.MIME_TYPE_DIR, name)
                ?: throw IOException("Could not create folder")
            return JSONObject().put("id", DocumentsContract.getDocumentId(created)).put("name", name).toString()
        }
    }

    fun rename(c: Context, treeStr: String, docId: String, rawNewName: String): String {
        requireEditor(c, treeStr)
        val newName = sanitizeName(rawNewName)
        if (treeStr == ALL_TREE) {
            val src = resolveAllFile(docId)
            if (!src.exists() || src == allRoot()) throw IOException("Cannot rename this item")
            val dst = File(src.parentFile ?: allRoot(), newName)
            if (dst.exists()) throw IOException("An item named \"$newName\" already exists")
            if (!src.renameTo(dst)) throw IOException("Rename failed")
            return JSONObject().put("id", relOf(dst)).put("name", dst.name).toString()
        } else {
            val treeUri = Uri.parse(treeStr)
            val docUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, docId)
            val renamed = DocumentsContract.renameDocument(c.contentResolver, docUri, newName)
                ?: throw IOException("Rename failed")
            return JSONObject().put("id", DocumentsContract.getDocumentId(renamed)).put("name", newName).toString()
        }
    }

    fun delete(c: Context, treeStr: String, docId: String): String {
        requireEditor(c, treeStr)
        if (treeStr == ALL_TREE) {
            val target = resolveAllFile(docId)
            if (!target.exists() || target == allRoot()) throw IOException("Cannot delete this item")
            if (!target.deleteRecursively()) throw IOException("Delete failed")
            return JSONObject().put("ok", true).toString()
        } else {
            val treeUri = Uri.parse(treeStr)
            val docUri = DocumentsContract.buildDocumentUriUsingTree(treeUri, docId)
            if (!DocumentsContract.deleteDocument(c.contentResolver, docUri)) throw IOException("Delete failed")
            return JSONObject().put("ok", true).toString()
        }
    }

    fun handleCommand(c: Context, api: Api, host: String, line: String) {
        val parts = line.removePrefix("pfs ").split('\t')
        val reqId = parts.getOrNull(0) ?: return
        val op = parts.getOrNull(1) ?: return
        pool.execute {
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
                    "thumb" -> {
                        val tree = parts.getOrNull(2) ?: throw IOException("Missing folder")
                        val doc = parts.getOrNull(3) ?: throw IOException("Missing file")
                        val name = parts.getOrNull(4) ?: ""
                        uploadThumb(c, api, host, reqId, tree, doc, name)
                    }
                    "put" -> {
                        val tree = parts.getOrNull(2) ?: throw IOException("Missing folder")
                        val parentDoc = parts.getOrNull(3) ?: ""
                        val name = parts.getOrNull(4) ?: throw IOException("Missing name")
                        val overwrite = parts.getOrNull(5) == "1"
                        api.post(host, "/pfs/reply?id=" + enc(reqId), putFile(c, api, host, reqId, tree, parentDoc, name, overwrite))
                    }
                    "mkdir" -> {
                        val tree = parts.getOrNull(2) ?: throw IOException("Missing folder")
                        val parentDoc = parts.getOrNull(3) ?: ""
                        val name = parts.getOrNull(4) ?: throw IOException("Missing name")
                        api.post(host, "/pfs/reply?id=" + enc(reqId), mkdir(c, tree, parentDoc, name))
                    }
                    "rename" -> {
                        val tree = parts.getOrNull(2) ?: throw IOException("Missing folder")
                        val doc = parts.getOrNull(3) ?: throw IOException("Missing item")
                        val newName = parts.getOrNull(4) ?: throw IOException("Missing new name")
                        api.post(host, "/pfs/reply?id=" + enc(reqId), rename(c, tree, doc, newName))
                    }
                    "delete" -> {
                        val tree = parts.getOrNull(2) ?: throw IOException("Missing folder")
                        val doc = parts.getOrNull(3) ?: throw IOException("Missing item")
                        api.post(host, "/pfs/reply?id=" + enc(reqId), delete(c, tree, doc))
                    }
                }
            }.onFailure { e ->
                runCatching { api.post(host, "/pfs/error?id=" + enc(reqId), e.message ?: "Failed") }
            }
        }
    }
}
