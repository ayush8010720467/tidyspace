<script lang="ts">
  /** A placeholder that takes the space content will take, so nothing jumps when it loads. */
  let { height = 16, width = "100%", radius = 6 }: { height?: number | string; width?: number | string; radius?: number } = $props();
  const css = (v: number | string) => (typeof v === "number" ? `${v}px` : v);
</script>

<span class="skeleton" style:height={css(height)} style:width={css(width)} style:border-radius="{radius}px" aria-hidden="true"></span>

<style>
  .skeleton {
    display: block;
    background: linear-gradient(90deg, var(--gridline) 25%, var(--border) 50%, var(--gridline) 75%);
    background-size: 200% 100%;
    animation: shimmer 1.4s ease-in-out infinite;
  }
  @keyframes shimmer {
    from {
      background-position: 100% 0;
    }
    to {
      background-position: -100% 0;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .skeleton {
      animation: none;
    }
  }
</style>
