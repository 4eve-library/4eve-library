export const SPEC: string;
export const BASE: string;
export const OPENAPI_URL: string;
export function schemaUrl(name: string): string;
export function loadDocuments(): Map<string, unknown>;
export function closeSchema<T>(node: T): T;
export interface Validator {
  /** Validate against a schema name ("release", "edition", ...) or "api:<Component>"; returns error strings. */
  validate(name: string, data: unknown): string[];
}
export function createValidator(options?: { closed?: boolean }): Validator;
export function bundleSchemaFor(relativePath: string): string | null;
export function validateBundle(validator: Validator, dir: string): { documents: number; records: number; problems: string[] };
