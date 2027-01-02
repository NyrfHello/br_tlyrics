package dev.brtlyrics.app

import android.annotation.SuppressLint
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.Path
import android.graphics.RectF
import android.graphics.RenderEffect
import android.graphics.RenderNode
import android.graphics.Shader
import android.graphics.Typeface
import android.os.Build
import android.text.Layout
import android.text.StaticLayout
import android.text.TextPaint
import android.text.TextUtils
import android.view.MotionEvent
import android.view.View
import android.view.ViewConfiguration
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

enum class HudAction {
    COLOR_NEXT,
    COLOR_PREV,
    STYLE_TOGGLE,
    OFFSET_RESET,
    MODE_CYCLE,
    IDLE_CYCLE,
    PREV,
    PLAY_PAUSE,
    NEXT,
    LANG_OPEN,
    CONTROLS_OPEN,
    ROTATE_TOGGLE,
    PIN_TOGGLE,
    HUD_TOGGLE,
}

data class ViewState(
    val bgIndex: Int,
    val style: StyleMode,
    val idleLabel: String,
    val modeLabel: String,
    val targetLang: String,
    val isDemo: Boolean,
    val playing: Boolean,
    val pinned: Boolean,
    val touchLocked: Boolean,
    val sourceLabel: String,
    val trackLabel: String,
    val lyricText: String,
    val lyricSingle: Boolean,
    val offsetMs: Long,
    val quotaWarn: Boolean,
    val progress: Float?,
    val hudAlpha: Float,
    val toastText: String?,
    val toastAlpha: Float,
)

interface LyricsViewCallbacks {
    fun onAction(action: HudAction)
    fun onStageTap()
    fun onStageSwipe(forward: Boolean)
    fun onTouchUnlock()
}

@SuppressLint("ViewConstructor")
class LyricsView(
    context: Context,
    private val callbacks: LyricsViewCallbacks,
) : View(context) {
    private val density = context.resources.displayMetrics.density
    private val scaledDensity = context.resources.displayMetrics.scaledDensity
    private val touchSlop = ViewConfiguration.get(context).scaledTouchSlop.toFloat()

    private val lyricTypeface: Typeface = try {
        Typeface.createFromAsset(context.assets, "fonts/LiberationSansNarrow-Regular.ttf")
    } catch (_: Exception) {
        Typeface.create("sans-serif-condensed", Typeface.NORMAL)
    }

    private val monoTypeface: Typeface = Typeface.MONOSPACE
    private val monoBoldTypeface: Typeface = Typeface.create(Typeface.MONOSPACE, Typeface.BOLD)

    private val bgPaint = Paint()
    private val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val strokePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        style = Paint.Style.STROKE
    }
    private val lyricPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
        typeface = lyricTypeface
        letterSpacing = -0.005f
    }
    private val lyricOutlinePaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
        typeface = lyricTypeface
        letterSpacing = -0.005f
        style = Paint.Style.STROKE
        strokeJoin = Paint.Join.ROUND
    }
    private val monoPaint = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
        typeface = monoTypeface
    }
    private val iconPaint = Paint(Paint.ANTI_ALIAS_FLAG)
    private val iconPath = Path()
    private val rectF = RectF()

    private var stageKey = ""
    private var stageBitmap: Bitmap? = null
    private var stageRenderNode: Any? = null
    private var stageWidthPx = 0
    private var stageHeightPx = 0
    private var blurScratch = IntArray(0)

    private var insetLeft = 0f
    private var insetTop = 0f
    private var insetRight = 0f
    private var insetBottom = 0f

    private var state: ViewState? = null
    private val hitRects = ArrayList<HitRect>(16)

    init {
        ViewCompat.setOnApplyWindowInsetsListener(this) { _, insets ->
            val mask = WindowInsetsCompat.Type.displayCutout() or WindowInsetsCompat.Type.systemBars()
            val bars = insets.getInsets(mask)
            insetLeft = bars.left.toFloat()
            insetTop = bars.top.toFloat()
            insetRight = bars.right.toFloat()
            insetBottom = bars.bottom.toFloat()
            invalidate()
            insets
        }
    }

    private var downX = 0f
    private var downY = 0f
    private var downHit: HitRect? = null
    private var longPressFired = false
    private val longPressRunnable = Runnable {
        if (state?.touchLocked == true) {
            longPressFired = true
            callbacks.onTouchUnlock()
        } else if (downHit?.action == HudAction.COLOR_NEXT) {
            longPressFired = true
            callbacks.onAction(HudAction.COLOR_PREV)
        }
    }

    fun updateState(next: ViewState) {
        if (next == state) return
        state = next
        invalidate()
    }

    override fun onDetachedFromWindow() {
        removeCallbacks(longPressRunnable)
        stageBitmap?.recycle()
        stageBitmap = null
        stageRenderNode = null
        stageKey = ""
        super.onDetachedFromWindow()
    }

    private fun dp(value: Float): Float = value * density
    private fun sp(value: Float): Float = value * scaledDensity

    private fun withAlpha(color: Int, factor: Float): Int {
        val a = (Color.alpha(color) * factor.coerceIn(0f, 1f)).roundToInt().coerceIn(0, 255)
        return Color.argb(a, Color.red(color), Color.green(color), Color.blue(color))
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        val st = state ?: return
        val theme = Constants.BG_COLORS[st.bgIndex]
        val w = width.toFloat()
        val h = height.toFloat()
        if (w <= 0f || h <= 0f) return

        hitRects.clear()
        bgPaint.color = theme.bg
        canvas.drawRect(0f, 0f, w, h, bgPaint)

        // Centered square brat lyric container (respects display cutouts/system bars).
        val topPad = insetTop + dp(52f)
        val botPad = insetBottom + dp(64f)
        val usableW = max(dp(120f), w - insetLeft - insetRight)
        val usableH = max(dp(120f), h - insetTop - insetBottom)
        val boxSize = min(usableW * 0.86f, usableH * 0.70f).coerceIn(dp(120f), dp(660f))
        val boxPad = dp(18f)
        val innerW = max(dp(40f), boxSize - boxPad * 2f)
        val innerH = max(dp(40f), boxSize - boxPad * 2f)
        val boxX = insetLeft + (usableW - boxSize) * 0.5f
        val availH = max(boxSize, h - topPad - botPad)
        val boxY = topPad + (availH - boxSize) * 0.5f
        val bleed = if (st.style == StyleMode.OUTLINE) dp(14f) else dp(8f)
        val stageW = ceil(innerW + bleed * 2f).toInt().coerceAtLeast(4)
        val stageH = ceil(innerH + bleed * 2f).toInt().coerceAtLeast(4)

        val text = st.lyricText.trim().lowercase()
        if (text.isNotEmpty()) {
            val ox = boxX + boxPad - bleed
            val oy = boxY + boxPad - bleed
            val key = "$text|${st.lyricSingle}|${st.bgIndex}|${st.style}|$stageW|$stageH"
            val blurRadius = if (st.style == StyleMode.OUTLINE) dp(0.95f) else dp(1.3f)

            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S && canvas.isHardwareAccelerated) {
                val existing = stageRenderNode as? RenderNode
                if (key != stageKey || existing == null || !existing.hasDisplayList()) {
                    stageKey = key
                    val node = existing ?: RenderNode("brat-stage").also {
                        stageRenderNode = it
                    }
                    node.setPosition(0, 0, stageW, stageH)
                    node.setRenderEffect(
                        RenderEffect.createBlurEffect(blurRadius, blurRadius, Shader.TileMode.CLAMP),
                    )
                    val rec = node.beginRecording(stageW, stageH)
                    drawLyricLayout(rec, text, st.lyricSingle, st.style, theme, innerW, innerH, bleed)
                    node.endRecording()
                }
                val node = stageRenderNode as? RenderNode
                if (node != null) {
                    canvas.save()
                    canvas.translate(ox, oy)
                    canvas.drawRenderNode(node)
                    canvas.restore()
                }
            } else {
                if (key != stageKey || stageBitmap == null || stageWidthPx != stageW || stageHeightPx != stageH) {
                    stageKey = key
                    if (stageBitmap == null || stageWidthPx != stageW || stageHeightPx != stageH) {
                        stageBitmap?.recycle()
                        stageBitmap = Bitmap.createBitmap(stageW, stageH, Bitmap.Config.ARGB_8888)
                        stageWidthPx = stageW
                        stageHeightPx = stageH
                    }
                    val bmp = stageBitmap!!
                    bmp.eraseColor(Color.TRANSPARENT)
                    val bc = Canvas(bmp)
                    drawLyricLayout(bc, text, st.lyricSingle, st.style, theme, innerW, innerH, bleed)
                    val r = blurRadius.roundToInt().coerceAtLeast(0)
                    if (r > 0) {
                        boxBlurBitmap(bmp, r)
                    }
                }
                stageBitmap?.let { canvas.drawBitmap(it, ox, oy, null) }
            }
        }

        // Touch-lock indicator pill only (subtle hint so user always knows how to unlock).
        if (st.touchLocked) {
            drawPillText(canvas, w - insetRight - dp(16f), insetTop + dp(16f), "locked · hold", theme, 0.75f, alignRight = true)
            return
        }

        if (st.hudAlpha > 0.01f) {
            drawHud(canvas, st, theme, w, h)
        } else {
            // Invisible corner hotspot so the HUD toggle remains tappable even when fully hidden.
            val hitSize = dp(48f)
            val rx = w - insetRight
            val ty = insetTop
            hitRects.add(HitRect(rx - hitSize, ty, rx, ty + hitSize, HudAction.HUD_TOGGLE))
        }

        // Toasts stay hidden when HUD is hidden (matching desktop and web).
        if (st.hudAlpha > 0.01f && st.toastText != null && st.toastAlpha > 0.01f) {
            val a = st.toastAlpha * st.hudAlpha
            monoPaint.textSize = sp(11.5f)
            monoPaint.typeface = monoTypeface
            val tw = monoPaint.measureText(st.toastText) + dp(24f)
            val th = dp(28f)
            val tx = (w - tw) * 0.5f
            val ty = h - insetBottom - dp(72f) - th + (1f - a) * dp(6f)
            rectF.set(tx, ty, tx + tw, ty + th)
            fillPaint.color = withAlpha(theme.hudBg, a)
            canvas.drawRoundRect(rectF, th * 0.5f, th * 0.5f, fillPaint)
            strokePaint.color = withAlpha(theme.hudInk, 0.18f * a)
            strokePaint.strokeWidth = dp(1f)
            canvas.drawRoundRect(rectF, th * 0.5f, th * 0.5f, strokePaint)
            drawCenteredText(canvas, st.toastText, tx + dp(12f), ty, tw - dp(24f), th, withAlpha(theme.hudInk, a), bold = false, center = true)
        }
    }

    private fun drawLyricLayout(
        canvas: Canvas,
        text: String,
        single: Boolean,
        style: StyleMode,
        theme: BgTheme,
        innerW: Float,
        innerH: Float,
        bleed: Float,
    ) {
        val layoutBleed = if (style == StyleMode.OUTLINE) dp(6f) else dp(2f)
        val fitW = max(dp(16f), innerW - layoutBleed * 2f)
        val fitH = max(dp(16f), innerH - layoutBleed * 2f)
        val align = if (single) Layout.Alignment.ALIGN_CENTER else Layout.Alignment.ALIGN_NORMAL
        val bestPx = findBestFontSize(text, fitW, fitH, align)

        lyricPaint.textSize = bestPx
        lyricPaint.color = theme.ink
        val layout = StaticLayout.Builder.obtain(text, 0, text.length, lyricPaint, fitW.toInt())
            .setAlignment(align)
            .setLineSpacing(0f, 1.06f)
            .setIncludePad(false)
            .build()

        val dx = bleed + layoutBleed
        val dy = bleed + layoutBleed + max(0f, (fitH - layout.height) * 0.5f)
        canvas.save()
        canvas.translate(dx, dy)
        if (style == StyleMode.OUTLINE) {
            lyricOutlinePaint.textSize = bestPx
            lyricOutlinePaint.color = theme.outline
            lyricOutlinePaint.strokeWidth = max(dp(1.5f), bestPx * 0.24f)
            val outlineLayout = StaticLayout.Builder.obtain(text, 0, text.length, lyricOutlinePaint, fitW.toInt())
                .setAlignment(align)
                .setLineSpacing(0f, 1.06f)
                .setIncludePad(false)
                .build()
            outlineLayout.draw(canvas)
        }
        layout.draw(canvas)
        canvas.restore()
    }

    private fun findBestFontSize(text: String, maxW: Float, maxH: Float, align: Layout.Alignment): Float {
        val minPx = max(10f, dp(10f)).toInt()
        val maxPx = max(minPx.toFloat(), maxW * 0.36f).toInt()
        var lo = minPx
        var hi = maxPx
        var best = minPx
        val nonCjkTokens = text.split(Regex("\\s+")).filter { it.isNotEmpty() && !hasCjk(it) }
        val wInt = maxW.toInt().coerceAtLeast(1)

        while (lo <= hi) {
            val mid = (lo + hi) / 2
            lyricPaint.textSize = mid.toFloat()
            var wordFits = true
            for (tok in nonCjkTokens) {
                if (lyricPaint.measureText(tok) > maxW) {
                    wordFits = false
                    break
                }
            }
            if (wordFits) {
                val layout = StaticLayout.Builder.obtain(text, 0, text.length, lyricPaint, wInt)
                    .setAlignment(align)
                    .setLineSpacing(0f, 1.06f)
                    .setIncludePad(false)
                    .build()
                var maxLineW = 0f
                for (i in 0 until layout.lineCount) {
                    maxLineW = max(maxLineW, layout.getLineWidth(i))
                }
                if (maxLineW <= maxW && layout.height <= maxH) {
                    best = mid
                    lo = mid + 1
                } else {
                    hi = mid - 1
                }
            } else {
                hi = mid - 1
            }
        }
        return best.toFloat()
    }

    private fun hasCjk(s: String): Boolean {
        for (ch in s) {
            val c = ch.code
            if (c == 0x3005 || c in 0x3040..0x30ff || c in 0x3400..0x9fff || c in 0xff65..0xff9f) {
                return true
            }
        }
        return false
    }

    private fun drawHud(canvas: Canvas, st: ViewState, theme: BgTheme, w: Float, h: Float) {
        val a = st.hudAlpha
        val slide = (1f - a) * dp(4f)
        val mxL = insetLeft + dp(14f)
        val mxR = insetRight + dp(14f)
        val myT = insetTop + dp(16f)
        val myB = insetBottom + dp(16f)
        val pillBg = withAlpha(theme.hudBg, a)
        val border = withAlpha(theme.hudInk, 0.16f * a)
        val ink = withAlpha(theme.hudInk, a)
        val interactive = a > 0.3f

        // Top-right cluster: [rotate] [pin/unpin] [eye hide/show].
        val eyeX = drawHudToggleBtn(canvas, st, theme, w, alpha = a)
        val topH = dp(30f)
        val topY = myT - slide

        val pinLabel = if (st.pinned) "unpin" else "pin"
        monoPaint.textSize = sp(11.5f)
        monoPaint.typeface = monoBoldTypeface
        val pinW = monoPaint.measureText(pinLabel) + dp(20f)
        val pinX = eyeX - dp(6f) - pinW
        rectF.set(pinX, topY, pinX + pinW, topY + topH)
        fillPaint.color = if (st.pinned) withAlpha(theme.hudInk, 0.16f * a) else pillBg
        canvas.drawRoundRect(rectF, topH * 0.5f, topH * 0.5f, fillPaint)
        strokePaint.color = border
        strokePaint.strokeWidth = dp(1f)
        canvas.drawRoundRect(rectF, topH * 0.5f, topH * 0.5f, strokePaint)
        drawCenteredText(canvas, pinLabel, pinX, topY, pinW, topH, ink, bold = true, center = true)
        if (interactive) {
            hitRects.add(HitRect(pinX, topY, pinX + pinW, topY + topH, HudAction.PIN_TOGGLE))
        }

        val rotSize = topH
        val rotX = pinX - dp(6f) - rotSize
        rectF.set(rotX, topY, rotX + rotSize, topY + rotSize)
        fillPaint.color = pillBg
        canvas.drawRoundRect(rectF, rotSize * 0.5f, rotSize * 0.5f, fillPaint)
        strokePaint.color = border
        strokePaint.strokeWidth = dp(1f)
        canvas.drawRoundRect(rectF, rotSize * 0.5f, rotSize * 0.5f, strokePaint)
        drawIconBtn(canvas, rotX, topY, rotSize, ink, HudAction.ROTATE_TOGGLE, interactive) { c, ox, oy ->
            drawRotateIcon(c, ox, oy, ink)
        }

        // Top-left track pill.
        if (st.trackLabel.isNotEmpty()) {
            val maxTw = max(0f, rotX - mxL - dp(8f))
            if (maxTw > dp(32f)) {
                monoPaint.textSize = sp(11.5f)
                monoPaint.typeface = monoTypeface
                val clipped = TextUtils.ellipsize(st.trackLabel, monoPaint, maxTw - dp(22f), TextUtils.TruncateAt.END).toString()
                val tw = min(maxTw, monoPaint.measureText(clipped) + dp(22f))
                rectF.set(mxL, topY, mxL + tw, topY + topH)
                fillPaint.color = pillBg
                canvas.drawRoundRect(rectF, topH * 0.5f, topH * 0.5f, fillPaint)
                strokePaint.color = border
                canvas.drawRoundRect(rectF, topH * 0.5f, topH * 0.5f, strokePaint)
                drawCenteredText(canvas, clipped, mxL + dp(11f), topY, tw - dp(22f), topH, ink, bold = false, center = false)
            }
        }

        // Bottom docks.
        val dockH = dp(38f)
        val chipH = dp(30f)
        val dockY = h - myB - dockH + slide
        val cy = dockY + dp(4f)
        val narrow = (w - insetLeft - insetRight) < dp(520f)
        val showTransportEnds = !narrow

        monoPaint.textSize = sp(11.5f)
        monoPaint.typeface = monoBoldTypeface
        val langCode = st.targetLang.lowercase()
        val langW = max(dp(32f), monoPaint.measureText(langCode) + dp(16f))
        val btn = dp(30f)
        val sepW = dp(7f)
        val rightW = if (showTransportEnds) {
            dp(8f) + btn * 3f + dp(4f) + sepW + langW + dp(2f) + btn
        } else {
            dp(8f) + btn + sepW + langW + dp(2f) + btn
        }
        val rightX = w - mxR - rightW
        rectF.set(rightX, dockY, rightX + rightW, dockY + dockH)
        fillPaint.color = pillBg
        canvas.drawRoundRect(rectF, dockH * 0.5f, dockH * 0.5f, fillPaint)
        strokePaint.color = border
        canvas.drawRoundRect(rectF, dockH * 0.5f, dockH * 0.5f, strokePaint)

        var cx = rightX + dp(4f)
        if (showTransportEnds) {
            drawIconBtn(canvas, cx, cy, btn, ink, HudAction.PREV, interactive) { c, ox, oy -> drawPrevIcon(c, ox, oy, ink) }
            cx += btn + dp(2f)
        }
        drawIconBtn(canvas, cx, cy, btn, ink, HudAction.PLAY_PAUSE, interactive) { c, ox, oy ->
            if (st.playing) drawPauseIcon(c, ox, oy, ink) else drawPlayIcon(c, ox, oy, ink)
        }
        cx += btn
        if (showTransportEnds) {
            cx += dp(2f)
            drawIconBtn(canvas, cx, cy, btn, ink, HudAction.NEXT, interactive) { c, ox, oy -> drawNextIcon(c, ox, oy, ink) }
            cx += btn
        }
        fillPaint.color = withAlpha(theme.hudInk, 0.18f * a)
        canvas.drawRect(cx + dp(3f), dockY + dp(11f), cx + dp(4f), dockY + dockH - dp(11f), fillPaint)
        cx += sepW
        drawChip(canvas, cx, cy, langW, chipH, langCode, ink, bold = true, warn = false, accent = null, HudAction.LANG_OPEN, interactive)
        cx += langW + dp(2f)
        drawChip(canvas, cx, cy, btn, chipH, "···", ink, bold = true, warn = false, accent = null, HudAction.CONTROLS_OPEN, interactive)

        // Left status dock.
        val maxLeftW = max(0f, rightX - mxL - dp(8f))
        monoPaint.textSize = sp(11.5f)
        monoPaint.typeface = monoTypeface
        val colorW = dp(30f)
        val styleW = if (narrow) 0f else monoPaint.measureText(st.style.label) + dp(16f)
        val offsetStr = if (!st.isDemo && st.offsetMs != 0L) {
            val s = if (st.offsetMs > 0) "+" else ""
            "$s${st.offsetMs}ms"
        } else {
            ""
        }
        val offsetW = if (offsetStr.isEmpty()) 0f else monoPaint.measureText(offsetStr) + dp(16f)
        val modeW = if (st.isDemo) 0f else monoPaint.measureText(st.modeLabel) + dp(16f)
        val idleW = if (st.isDemo || narrow) 0f else monoPaint.measureText(st.idleLabel) + dp(16f)
        val fixedW = dp(8f) + colorW + styleW + sepW + offsetW + modeW + idleW
        val rawSrcW = monoPaint.measureText(st.sourceLabel) + dp(12f)
        val srcW = min(rawSrcW, max(0f, maxLeftW - fixedW))
        val leftW = min(maxLeftW, fixedW + srcW)

        rectF.set(mxL, dockY, mxL + leftW, dockY + dockH)
        fillPaint.color = pillBg
        canvas.drawRoundRect(rectF, dockH * 0.5f, dockH * 0.5f, fillPaint)
        strokePaint.color = border
        canvas.drawRoundRect(rectF, dockH * 0.5f, dockH * 0.5f, strokePaint)

        var lx = mxL + dp(4f)
        // Color swatch dot.
        val sx = lx + colorW * 0.5f
        val sy = cy + chipH * 0.5f
        fillPaint.color = withAlpha(theme.bg, a)
        canvas.drawCircle(sx, sy, dp(5.5f), fillPaint)
        strokePaint.color = ink
        strokePaint.strokeWidth = dp(1.5f)
        canvas.drawCircle(sx, sy, dp(5.5f), strokePaint)
        if (interactive) {
            hitRects.add(HitRect(lx, cy, lx + colorW, cy + chipH, HudAction.COLOR_NEXT))
        }
        lx += colorW

        if (!narrow) {
            drawChip(canvas, lx, cy, styleW, chipH, st.style.label, ink, bold = false, warn = false, accent = null, HudAction.STYLE_TOGGLE, interactive)
            lx += styleW
        }
        fillPaint.color = withAlpha(theme.hudInk, 0.18f * a)
        canvas.drawRect(lx + dp(3f), dockY + dp(11f), lx + dp(4f), dockY + dockH - dp(11f), fillPaint)
        lx += sepW

        if (srcW > dp(16f)) {
            val clippedSrc = TextUtils.ellipsize(st.sourceLabel, monoPaint, srcW - dp(10f), TextUtils.TruncateAt.END).toString()
            drawCenteredText(canvas, clippedSrc, lx + dp(5f), cy, srcW - dp(10f), chipH, withAlpha(theme.hudInk, 0.78f * a), bold = false, center = false)
            lx += srcW
        }
        if (offsetStr.isNotEmpty() && lx + offsetW <= mxL + leftW - dp(2f)) {
            drawChip(canvas, lx, cy, offsetW, chipH, offsetStr, ink, bold = false, warn = false, accent = withAlpha(theme.hudInk, 0.12f * a), HudAction.OFFSET_RESET, interactive)
            lx += offsetW
        }
        if (!st.isDemo && lx + modeW <= mxL + leftW - dp(2f)) {
            drawChip(canvas, lx, cy, modeW, chipH, st.modeLabel, ink, bold = false, warn = st.quotaWarn, accent = null, HudAction.MODE_CYCLE, interactive)
            lx += modeW
        }
        if (!st.isDemo && !narrow && lx + idleW <= mxL + leftW - dp(2f)) {
            drawChip(canvas, lx, cy, idleW, chipH, st.idleLabel, ink, bold = false, warn = false, accent = null, HudAction.IDLE_CYCLE, interactive)
        }

        // Bottom 2.5dp progress hairline (above navigation bar inset).
        val prog = st.progress
        if (prog != null) {
            val barH = dp(2.5f)
            val barBottom = h - insetBottom
            fillPaint.color = withAlpha(theme.hudInk, 0.12f * a)
            canvas.drawRect(insetLeft, barBottom - barH, w - insetRight, barBottom, fillPaint)
            fillPaint.color = withAlpha(theme.hudInk, 0.55f * a)
            canvas.drawRect(insetLeft, barBottom - barH, insetLeft + (w - insetLeft - insetRight) * prog.coerceIn(0f, 1f), barBottom, fillPaint)
        }
    }

    private fun drawPillText(canvas: Canvas, edgeX: Float, y: Float, text: String, theme: BgTheme, alpha: Float, alignRight: Boolean) {
        monoPaint.textSize = sp(11f)
        monoPaint.typeface = monoTypeface
        val pw = monoPaint.measureText(text) + dp(20f)
        val ph = dp(26f)
        val px = if (alignRight) edgeX - pw else edgeX
        rectF.set(px, y, px + pw, y + ph)
        fillPaint.color = withAlpha(theme.hudBg, alpha)
        canvas.drawRoundRect(rectF, ph * 0.5f, ph * 0.5f, fillPaint)
        drawCenteredText(canvas, text, px, y, pw, ph, withAlpha(theme.hudInk, alpha), bold = false, center = true)
    }

    private fun drawChip(
        canvas: Canvas,
        x: Float,
        y: Float,
        w: Float,
        h: Float,
        label: String,
        ink: Int,
        bold: Boolean,
        warn: Boolean,
        accent: Int?,
        action: HudAction,
        interactive: Boolean,
    ) {
        if (accent != null) {
            rectF.set(x, y, x + w, y + h)
            fillPaint.color = accent
            canvas.drawRoundRect(rectF, h * 0.5f, h * 0.5f, fillPaint)
        }
        drawCenteredText(canvas, label, x, y, w, h, ink, bold, center = true)
        if (warn) {
            fillPaint.color = ink
            canvas.drawCircle(x + w - dp(5f), y + dp(6f), dp(2.2f), fillPaint)
        }
        if (interactive) {
            hitRects.add(HitRect(x, y, x + w, y + h, action))
        }
    }

    private fun drawIconBtn(
        canvas: Canvas,
        x: Float,
        y: Float,
        size: Float,
        ink: Int,
        action: HudAction,
        interactive: Boolean,
        drawIcon: (Canvas, Float, Float) -> Unit,
    ) {
        iconPaint.color = ink
        drawIcon(canvas, x + (size - dp(14f)) * 0.5f, y + (size - dp(14f)) * 0.5f)
        if (interactive) {
            hitRects.add(HitRect(x, y, x + size, y + size, action))
        }
    }

    private fun drawCenteredText(canvas: Canvas, text: String, x: Float, y: Float, w: Float, h: Float, color: Int, bold: Boolean, center: Boolean) {
        monoPaint.textSize = sp(11.5f)
        monoPaint.typeface = if (bold) monoBoldTypeface else monoTypeface
        monoPaint.color = color
        val fm = monoPaint.fontMetrics
        val baseline = y + (h - (fm.bottom - fm.top)) * 0.5f - fm.top
        val tx = if (center) x + (w - monoPaint.measureText(text)) * 0.5f else x
        canvas.drawText(text, tx, baseline, monoPaint)
    }

    private fun drawHudToggleBtn(
        canvas: Canvas,
        st: ViewState,
        theme: BgTheme,
        w: Float,
        alpha: Float,
    ): Float {
        val mxR = insetRight + dp(14f)
        val myT = insetTop + dp(16f)
        val size = dp(30f)
        val x = w - mxR - size
        val y = myT - (1f - st.hudAlpha) * dp(4f)
        rectF.set(x, y, x + size, y + size)
        fillPaint.color = withAlpha(theme.hudBg, alpha)
        canvas.drawRoundRect(rectF, size * 0.5f, size * 0.5f, fillPaint)
        strokePaint.color = withAlpha(theme.hudInk, 0.16f * alpha)
        strokePaint.strokeWidth = dp(1f)
        canvas.drawRoundRect(rectF, size * 0.5f, size * 0.5f, strokePaint)
        val ink = withAlpha(theme.hudInk, alpha)
        drawEyeIcon(canvas, x + (size - dp(14f)) * 0.5f, y + (size - dp(14f)) * 0.5f, ink)
        hitRects.add(HitRect(x, y, x + size, y + size, HudAction.HUD_TOGGLE))
        return x
    }

    private fun drawRotateIcon(canvas: Canvas, ox: Float, oy: Float, color: Int) {
        val s = dp(14f) / 16f
        strokePaint.color = color
        strokePaint.strokeWidth = dp(1.4f)
        rectF.set(ox + 3f * s, oy + 3f * s, ox + 13f * s, oy + 13f * s)
        canvas.drawArc(rectF, -60f, 270f, false, strokePaint)
        iconPaint.color = color
        iconPath.reset()
        iconPath.moveTo(ox + 10.5f * s, oy + 1.5f * s)
        iconPath.lineTo(ox + 12.8f * s, oy + 4.8f * s)
        iconPath.lineTo(ox + 8.9f * s, oy + 5.2f * s)
        iconPath.close()
        canvas.drawPath(iconPath, iconPaint)
    }

    private fun drawEyeIcon(canvas: Canvas, ox: Float, oy: Float, color: Int) {
        val s = dp(14f) / 16f
        strokePaint.color = color
        strokePaint.strokeWidth = dp(1.4f)
        iconPath.reset()
        iconPath.moveTo(ox + 1.5f * s, oy + 8f * s)
        iconPath.quadTo(ox + 8f * s, oy + 2.5f * s, ox + 14.5f * s, oy + 8f * s)
        iconPath.quadTo(ox + 8f * s, oy + 13.5f * s, ox + 1.5f * s, oy + 8f * s)
        iconPath.close()
        canvas.drawPath(iconPath, strokePaint)
        iconPaint.color = color
        canvas.drawCircle(ox + 8f * s, oy + 8f * s, 2.0f * s, iconPaint)
    }

    private fun drawPrevIcon(canvas: Canvas, ox: Float, oy: Float, color: Int) {
        val s = dp(14f) / 16f
        iconPaint.color = color
        canvas.drawRect(ox + 3f * s, oy + 3f * s, ox + 4.5f * s, oy + 13f * s, iconPaint)
        iconPath.reset()
        iconPath.moveTo(ox + 5.5f * s, oy + 8f * s)
        iconPath.lineTo(ox + 13f * s, oy + 3f * s)
        iconPath.lineTo(ox + 13f * s, oy + 13f * s)
        iconPath.close()
        canvas.drawPath(iconPath, iconPaint)
    }

    private fun drawNextIcon(canvas: Canvas, ox: Float, oy: Float, color: Int) {
        val s = dp(14f) / 16f
        iconPaint.color = color
        canvas.drawRect(ox + 11.5f * s, oy + 3f * s, ox + 13f * s, oy + 13f * s, iconPaint)
        iconPath.reset()
        iconPath.moveTo(ox + 3f * s, oy + 3f * s)
        iconPath.lineTo(ox + 10.5f * s, oy + 8f * s)
        iconPath.lineTo(ox + 3f * s, oy + 13f * s)
        iconPath.close()
        canvas.drawPath(iconPath, iconPaint)
    }

    private fun drawPlayIcon(canvas: Canvas, ox: Float, oy: Float, color: Int) {
        val s = dp(14f) / 16f
        iconPaint.color = color
        iconPath.reset()
        iconPath.moveTo(ox + 4.5f * s, oy + 2.5f * s)
        iconPath.lineTo(ox + 13.5f * s, oy + 8f * s)
        iconPath.lineTo(ox + 4.5f * s, oy + 13.5f * s)
        iconPath.close()
        canvas.drawPath(iconPath, iconPaint)
    }

    private fun drawPauseIcon(canvas: Canvas, ox: Float, oy: Float, color: Int) {
        val s = dp(14f) / 16f
        iconPaint.color = color
        canvas.drawRect(ox + 4f * s, oy + 3f * s, ox + 7f * s, oy + 13f * s, iconPaint)
        canvas.drawRect(ox + 9f * s, oy + 3f * s, ox + 12f * s, oy + 13f * s, iconPaint)
    }

    @SuppressLint("ClickableViewAccessibility")
    override fun onTouchEvent(event: MotionEvent): Boolean {
        val locked = state?.touchLocked == true
        when (event.actionMasked) {
            MotionEvent.ACTION_DOWN -> {
                downX = event.x
                downY = event.y
                longPressFired = false
                downHit = if (locked) null else hitRects.asReversed().firstOrNull { it.contains(event.x, event.y) }
                if (locked || downHit?.action == HudAction.COLOR_NEXT) {
                    postDelayed(longPressRunnable, 650L)
                }
                return true
            }
            MotionEvent.ACTION_MOVE -> {
                if (abs(event.x - downX) > touchSlop || abs(event.y - downY) > touchSlop) {
                    removeCallbacks(longPressRunnable)
                }
                return true
            }
            MotionEvent.ACTION_UP -> {
                removeCallbacks(longPressRunnable)
                if (longPressFired || locked) {
                    return true
                }
                val dx = event.x - downX
                val dy = event.y - downY
                val hit = downHit
                downHit = null
                if (hit != null && abs(dx) <= touchSlop * 2f && abs(dy) <= touchSlop * 2f) {
                    callbacks.onAction(hit.action)
                } else if (abs(dx) > dp(64f) && abs(dx) > abs(dy) * 1.5f) {
                    callbacks.onStageSwipe(forward = dx < 0f)
                } else if (abs(dx) <= touchSlop && abs(dy) <= touchSlop) {
                    callbacks.onStageTap()
                }
                return true
            }
            MotionEvent.ACTION_CANCEL -> {
                removeCallbacks(longPressRunnable)
                downHit = null
                return true
            }
        }
        return super.onTouchEvent(event)
    }

    // 3-pass separable premultiplied-alpha box blur for Android 8-11 (API 26-30) fallback.
    private fun boxBlurBitmap(bmp: Bitmap, radius: Int) {
        val w = bmp.width
        val h = bmp.height
        val count = w * h
        if (blurScratch.size < count * 8) {
            blurScratch = IntArray(count * 8)
        }
        val tmp = blurScratch
        bmp.getPixels(tmp, 0, w, 0, 0, w, h)
        val aOff = 0
        val rOff = count
        val gOff = count * 2
        val bOff = count * 3
        val scratchOff = count * 4
        for (i in count - 1 downTo 0) {
            val p = tmp[i]
            val a = (p ushr 24) and 0xff
            val r = (((p ushr 16) and 0xff) * a + 127) / 255
            val g = (((p ushr 8) and 0xff) * a + 127) / 255
            val b = ((p and 0xff) * a + 127) / 255
            tmp[aOff + i] = a
            tmp[rOff + i] = r
            tmp[gOff + i] = g
            tmp[bOff + i] = b
        }
        val diam = radius * 2 + 1
        val mul = radius + 1

        repeat(3) {
            for (ch in 0 until 4) {
                val src = ch * count
                val dst = scratchOff + ch * count
                for (y in 0 until h) {
                    val row = y * w
                    var sum = tmp[src + row] * mul
                    for (x in 1..radius) {
                        sum += tmp[src + row + min(x, w - 1)]
                    }
                    for (x in 0 until w) {
                        tmp[dst + row + x] = sum / diam
                        sum += tmp[src + row + min(x + radius + 1, w - 1)] - tmp[src + row + max(0, x - radius)]
                    }
                }
                for (x in 0 until w) {
                    var sum = tmp[dst + x] * mul
                    for (y in 1..radius) {
                        sum += tmp[dst + min(y, h - 1) * w + x]
                    }
                    for (y in 0 until h) {
                        tmp[src + y * w + x] = sum / diam
                        sum += tmp[dst + min(y + radius + 1, h - 1) * w + x] - tmp[dst + max(0, y - radius) * w + x]
                    }
                }
            }
        }

        val out = IntArray(count)
        for (i in 0 until count) {
            val a = tmp[aOff + i].coerceIn(0, 255)
            out[i] = if (a == 0) {
                0
            } else {
                val r = ((tmp[rOff + i] * 255) / a).coerceIn(0, 255)
                val g = ((tmp[gOff + i] * 255) / a).coerceIn(0, 255)
                val b = ((tmp[bOff + i] * 255) / a).coerceIn(0, 255)
                (a shl 24) or (r shl 16) or (g shl 8) or b
            }
        }
        bmp.setPixels(out, 0, w, 0, 0, w, h)
    }

    private data class HitRect(
        val l: Float,
        val t: Float,
        val r: Float,
        val b: Float,
        val action: HudAction,
    ) {
        fun contains(x: Float, y: Float): Boolean = x in l..r && y in t..b
    }
}
