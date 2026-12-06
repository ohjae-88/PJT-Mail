<script lang="ts">
  import '$lib/mode';
  import 'pretendard/dist/web/variable/pretendardvariable.css';
  import '$lib/theme.css';
  import '$lib/mail.css';

  let { children } = $props();
</script>

{@render children()}
