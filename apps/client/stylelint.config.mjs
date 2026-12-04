export default {
  extends: ['stylelint-config-standard-scss', 'stylelint-config-recommended-vue/scss'],
  plugins: ['@stylistic/stylelint-plugin'],
  rules: {
    '@stylistic/scss/block-opening-brace-newline-after': 'always',
    '@stylistic/scss/block-closing-brace-newline-before': 'always',
    '@stylistic/scss/declaration-block-semicolon-newline-after': 'always',
    '@stylistic/scss/indentation': 2,
  },
}
