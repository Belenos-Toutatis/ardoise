// Run before every test file (vite.config.ts).
import { vi } from 'vitest';

// Tests compare wording: the French catalogue keeps the ordinary spaces of its file, which the tests type as such.
// `i18n.spacing.test.ts` undoes this and checks the spacing itself.
vi.mock('./i18n-core', async (original) => ({
  ...(await original<typeof import('./i18n-core')>()),
  frenchSpacing: <T>(messages: T) => messages,
}));
