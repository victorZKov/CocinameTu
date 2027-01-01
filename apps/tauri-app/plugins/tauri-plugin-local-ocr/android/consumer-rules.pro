# ML Kit descubre sus componentes por reflexión a partir del manifiesto. Sin estas reglas, R8 los elimina
# y la app se cierra al arrancar en la compilación de release.
-keep class * implements com.google.firebase.components.ComponentRegistrar { <init>(); }
-keep class com.google.mlkit.** { *; }
