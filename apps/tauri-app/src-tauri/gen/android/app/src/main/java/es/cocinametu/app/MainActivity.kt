package es.cocinametu.app

import android.graphics.Color
import android.os.Bundle
import android.view.View
import android.webkit.WebView
import androidx.activity.SystemBarStyle
import androidx.activity.enableEdgeToEdge
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    // La página es siempre clara: con el móvil en modo oscuro, Android pondría la hora en blanco.
    val darkIcons = SystemBarStyle.light(Color.TRANSPARENT, Color.TRANSPARENT)
    enableEdgeToEdge(statusBarStyle = darkIcons, navigationBarStyle = darkIcons)
    super.onCreate(savedInstanceState)
    if (webViewMajor() < FIRST_WEBVIEW_WITH_SAFE_AREA) keepContentOffSystemBars()
  }

  /** Un WebView antiguo da 0 en `env(safe-area-inset-*)` y el texto queda debajo de la hora. */
  private fun keepContentOffSystemBars() {
    val content = findViewById<View>(android.R.id.content)
    content.setBackgroundColor(Color.parseColor(PAGE_BACKGROUND))
    ViewCompat.setOnApplyWindowInsetsListener(content) { view, insets ->
      val bars =
        insets.getInsets(
          WindowInsetsCompat.Type.systemBars() or
            WindowInsetsCompat.Type.displayCutout() or
            WindowInsetsCompat.Type.ime()
        )
      view.setPadding(bars.left, bars.top, bars.right, bars.bottom)
      WindowInsetsCompat.CONSUMED
    }
  }

  private fun webViewMajor(): Int =
    WebView.getCurrentWebViewPackage()?.versionName?.substringBefore('.')?.toIntOrNull() ?: 0

  private companion object {
    const val FIRST_WEBVIEW_WITH_SAFE_AREA = 144
    const val PAGE_BACKGROUND = "#FAF8F5"
  }
}
